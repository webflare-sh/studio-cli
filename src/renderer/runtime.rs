use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rquickjs::{Context, Ctx, Error, Object, Runtime, Value, atom::PredefinedAtom};

use super::artifact::Categories;
use crate::{CliError, diagnostics::Family};

#[derive(Debug, Clone, Copy)]
pub struct RuntimeLimits {
    pub memory_limit_bytes: usize,
    pub max_stack_size_bytes: usize,
    /// Separate execution budget for startup and each API call.
    pub timeout: Duration,
}

impl Default for RuntimeLimits {
    fn default() -> Self {
        Self {
            memory_limit_bytes: 64 * 1024 * 1024,
            // Leave room for Rust and QuickJS error handling on a 2 MiB thread.
            max_stack_size_bytes: 1024 * 1024,
            timeout: Duration::from_secs(10),
        }
    }
}

pub(super) struct Engine {
    context: Context,
    timeout: Duration,
    categories: Categories,
}

struct InterruptGuard<'a>(&'a Runtime);

impl Drop for InterruptGuard<'_> {
    fn drop(&mut self) {
        self.0.set_interrupt_handler(None);
    }
}

fn timeout_error() -> CliError {
    CliError::new(
        Family::Internal,
        "renderer-timeout",
        "QuickJS execution timed out",
    )
}

fn memory_limit() -> CliError {
    CliError::new(
        Family::Internal,
        "renderer-memory-limit",
        "QuickJS memory limit exceeded",
    )
}

fn stack_limit() -> CliError {
    CliError::new(
        Family::Internal,
        "renderer-stack-limit",
        "QuickJS stack limit exceeded",
    )
}

fn resource_limit(error: &Object<'_>, remaining: usize) -> rquickjs::Result<Option<CliError>> {
    let name: Option<String> = error.get(PredefinedAtom::Name)?;
    if matches!(name.as_deref(), Some("InternalError" | "RangeError")) {
        let message = error
            .get::<_, Option<String>>(PredefinedAtom::Message)?
            .unwrap_or_default();
        // The error object can fit while its message allocation fails.
        if message.starts_with("out of memory")
            || (name.as_deref() == Some("InternalError")
                && matches!(message.as_str(), "" | "Invalid error message"))
        {
            return Ok(Some(memory_limit()));
        }
        if message.starts_with("stack overflow") || message == "Maximum call stack size exceeded" {
            return Ok(Some(stack_limit()));
        }
        if message == "interrupted" {
            return Ok(Some(timeout_error()));
        }
    }
    if remaining > 0 {
        if let Some(cause) = error.get::<_, Value>("cause")?.as_object() {
            return resource_limit(cause, remaining - 1);
        }
    }
    Ok(None)
}

fn manifest_location(source: &str, code: &str, offset: Option<usize>) -> Option<(usize, usize)> {
    // The renderer indexes the original JS string in UTF-16 code units.
    if let Some(offset) = offset {
        let (mut line, mut column) = (1, 1);
        for unit in source.encode_utf16().take(offset) {
            if unit == u16::from(b'\n') {
                line += 1;
                column = 1;
            } else {
                column += 1;
            }
        }
        return Some((line, column));
    }

    // The embedded renderer discards JSON.parse's position for syntax errors.
    // Recover it without changing the Studio diagnostic or parsing valid input again.
    if code != "invalid-json" {
        return None;
    }
    let error = serde_json::from_str::<serde::de::IgnoredAny>(source).err()?;
    let line = source.split('\n').nth(error.line() - 1)?;
    let byte = if error.is_eof() {
        line.len()
    } else {
        error.column().saturating_sub(1)
    };
    let column = line.get(..byte)?.encode_utf16().count() + 1;
    Some((error.line(), column))
}

impl Engine {
    pub fn new(limits: RuntimeLimits, categories: Categories) -> Result<Self, CliError> {
        // QuickJS treats zero limits as unlimited. Allow enough space for its
        // intrinsic objects to initialize before script evaluation can fail.
        if limits.memory_limit_bytes < 256 * 1024 {
            return Err(memory_limit());
        }
        if limits.max_stack_size_bytes == 0 {
            return Err(stack_limit());
        }
        let rt = Runtime::new().map_err(|_| memory_limit())?;
        rt.set_memory_limit(limits.memory_limit_bytes);
        rt.set_max_stack_size(limits.max_stack_size_bytes);
        let context = Context::full(&rt).map_err(|_| memory_limit())?;
        Ok(Self {
            context,
            timeout: limits.timeout,
            categories,
        })
    }

    pub fn execute<T>(
        &self,
        action: impl FnOnce(&Ctx<'_>) -> rquickjs::Result<T>,
    ) -> Result<T, CliError> {
        self.execute_with_manifest(None, action)
    }

    pub fn execute_with_manifest<T>(
        &self,
        manifest: Option<&str>,
        action: impl FnOnce(&Ctx<'_>) -> rquickjs::Result<T>,
    ) -> Result<T, CliError> {
        let start = Instant::now();
        let timeout = self.timeout;
        let timed_out = Arc::new(AtomicBool::new(false));
        let interrupted = Arc::clone(&timed_out);
        let rt = self.context.runtime();
        rt.set_interrupt_handler(Some(Box::new(move || {
            if start.elapsed() >= timeout {
                interrupted.store(true, Ordering::Relaxed);
                return true;
            }
            false
        })));
        let result = {
            // Context::with holds the runtime lock. Clear the handler after it unlocks.
            let _guard = InterruptGuard(rt);
            self.context
                .with(|ctx| action(&ctx).map_err(|error| self.diagnostic(&ctx, error, manifest)))
        };
        if timed_out.load(Ordering::Relaxed) || start.elapsed() >= timeout {
            return Err(timeout_error());
        }
        result
    }

    fn diagnostic(&self, ctx: &Ctx<'_>, mut error: Error, manifest: Option<&str>) -> CliError {
        // UTF-8 conversion can return Error::Unknown with a pending QuickJS OOM.
        // Reading the exception's own fields can also fail. Try that new exception
        // once, always consuming it even if a getter keeps throwing.
        let mut thrown = ctx.catch();
        for _ in 0..2 {
            let Some(exception) = thrown.as_object() else {
                break;
            };
            match self.exception_diagnostic(exception, manifest) {
                Ok(diagnostic) => return diagnostic,
                Err(next) => {
                    error = next;
                    thrown = ctx.catch();
                }
            }
        }
        // QuickJS throws null if even allocating the out-of-memory error fails.
        if matches!(error, Error::Allocation) || thrown.is_null() {
            return memory_limit();
        }
        CliError::new(Family::Internal, "renderer-runtime", error.to_string())
    }

    fn exception_diagnostic(
        &self,
        error: &Object<'_>,
        manifest: Option<&str>,
    ) -> rquickjs::Result<CliError> {
        // Studio errors may wrap a resource failure. Bound traversal for cyclic causes.
        if let Some(limit) = resource_limit(error, 4)? {
            return Ok(limit);
        }
        let name: String = error.get(PredefinedAtom::Name)?;
        let message: String = error.get(PredefinedAtom::Message)?;
        let unknown = || {
            CliError::new(
                Family::Internal,
                "renderer-runtime",
                format!("{name}: {message}"),
            )
        };
        let family = match name.as_str() {
            "ThemeManifestError" => Family::Manifest,
            "ThemeBundleError" => Family::Bundle,
            "LiquidValidationError" => Family::Liquid,
            "RenderError" => Family::Render,
            "CssValidationError" => Family::Css,
            _ => return Ok(unknown()),
        };
        let code: String = error.get("code")?;
        let Some(code) = self
            .categories
            .get(&family)
            .and_then(|codes| codes.iter().find(|&&known| known == code))
        else {
            return Ok(unknown());
        };
        let mut diagnostic = CliError::new(family, *code, message);
        // Manifest paths are arrays of JSON keys. Other classes store filenames.
        diagnostic.file = if family == Family::Manifest {
            Some("theme.json".into())
        } else {
            error.get::<_, Option<String>>("path")?.map(Into::into)
        };
        diagnostic.line = error.get("line")?;
        diagnostic.column = error.get("column")?;
        if family == Family::Manifest && (diagnostic.line.is_none() || diagnostic.column.is_none())
        {
            let offset = error.get("offset")?;
            if let Some((line, column)) =
                manifest.and_then(|source| manifest_location(source, code, offset))
            {
                diagnostic.line.get_or_insert(line);
                diagnostic.column.get_or_insert(column);
            }
        }
        Ok(diagnostic)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::renderer::{BundleData, BundleEntry, Renderer};

    fn assert_limit(limits: RuntimeLimits, script: &str, code: &str) {
        let engine = Engine::new(limits, Categories::new()).unwrap();
        let error = engine.execute(|ctx| ctx.eval::<(), _>(script)).unwrap_err();
        assert_eq!(error.family, Family::Internal);
        assert_eq!(error.code, code, "{error:?}");
    }

    #[test]
    fn interrupt_stops_an_infinite_loop() {
        let start = Instant::now();
        assert_limit(
            RuntimeLimits {
                timeout: Duration::from_millis(25),
                ..RuntimeLimits::default()
            },
            "while (true) {}",
            "renderer-timeout",
        );
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn timeouts_are_scoped_to_one_execution() {
        let engine = Engine::new(
            RuntimeLimits {
                timeout: Duration::from_millis(50),
                ..RuntimeLimits::default()
            },
            Categories::new(),
        )
        .unwrap();
        let error = engine
            .execute(|ctx| {
                // Even a caller that consumes the interrupt cannot report success.
                ctx.eval::<(), _>("while (true) {}").unwrap_err();
                ctx.catch();
                Ok(())
            })
            .unwrap_err();
        assert_eq!(error.code, "renderer-timeout");

        // Check for a stale handler before execute installs a fresh one.
        engine.context.with(|ctx| {
            ctx.eval::<(), _>("for (let i = 0; i < 100000; ++i) {}")
                .unwrap();
        });
        assert_eq!(
            engine.execute(|ctx| ctx.eval::<i32, _>("6 * 7")).unwrap(),
            42
        );
        let error = engine
            .execute(|ctx| ctx.eval::<(), _>("while (true) {}"))
            .unwrap_err();
        assert_eq!(error.code, "renderer-timeout");
    }

    #[test]
    fn utf8_conversion_oom_is_consumed_before_reuse() {
        let engine = Engine::new(
            RuntimeLimits {
                memory_limit_bytes: 4 * 1024 * 1024,
                ..RuntimeLimits::default()
            },
            Categories::new(),
        )
        .unwrap();
        let error = engine
            .execute(|ctx| {
                let result: Value = ctx.eval("'雪'.repeat(256 * 1024)").unwrap();
                let json = ctx.json_stringify(result).unwrap().unwrap();
                // The UTF-16 JSON fits. Leave too little room for its separate UTF-8 copy.
                let _pressure: Value = ctx.eval("new Uint8Array(3 * 1024 * 1024)").unwrap();
                let utf8 = json.to_string();
                assert!(matches!(utf8, Err(Error::Unknown)));
                utf8
            })
            .unwrap_err();
        assert_eq!(error.code, "renderer-memory-limit", "{error:?}");
        let next = engine
            .execute(|ctx| {
                assert_eq!(ctx.catch().type_of(), rquickjs::Type::Uninitialized);
                ctx.eval::<String, _>("JSON.stringify('雪')")
            })
            .unwrap();
        assert_eq!(next, r#""雪""#);
    }

    #[test]
    fn exceptions_during_diagnostic_conversion_are_bounded_and_consumed() {
        let engine = Engine::new(RuntimeLimits::default(), Categories::new()).unwrap();
        let error = engine
            .execute(|ctx| ctx.eval::<(), _>("throw { get name() { throw this; } }"))
            .unwrap_err();
        assert_eq!(error.code, "renderer-runtime");
        let error = engine
            .execute::<()>(|ctx| {
                assert_eq!(ctx.catch().type_of(), rquickjs::Type::Uninitialized);
                Err(Error::Unknown)
            })
            .unwrap_err();
        assert_eq!(error.code, "renderer-runtime");
    }

    #[test]
    fn validate_theme_bundle_obeys_call_limits_after_startup() {
        let defaults = RuntimeLimits::default();
        let mut renderer = Renderer::new(defaults).unwrap();
        let mut bundles: BTreeMap<String, BTreeMap<String, BundleData>> = serde_json::from_str(
            include_str!("../../embedded/conformance/fixtures/content-v4/bundles.json"),
        )
        .unwrap();
        let entries: Vec<_> = bundles
            .remove("fallback")
            .unwrap()
            .into_iter()
            .map(|(path, data)| BundleEntry { path, data })
            .collect();

        // Set the budgets after the verified renderer has loaded, so a failed
        // startup cannot satisfy a validation assertion.
        renderer.engine.timeout = Duration::from_micros(100);
        let error = renderer.validate_theme_bundle(&entries, None).unwrap_err();
        assert_eq!(error.code, "renderer-timeout", "{error:?}");
        renderer.engine.timeout = defaults.timeout;

        let rt = renderer.engine.context.runtime();
        rt.set_max_stack_size(4 * 1024);
        let error = renderer.validate_theme_bundle(&entries, None).unwrap_err();
        assert_eq!(error.code, "renderer-stack-limit", "{error:?}");
        rt.set_max_stack_size(defaults.max_stack_size_bytes);

        rt.run_gc();
        rt.set_memory_limit(rt.memory_usage().malloc_size as usize + 64 * 1024);
        let error = renderer.validate_theme_bundle(&entries, None).unwrap_err();
        assert_eq!(error.code, "renderer-memory-limit", "{error:?}");
        rt.set_memory_limit(defaults.memory_limit_bytes);
        renderer.validate_theme_bundle(&entries, None).unwrap();
    }

    #[test]
    fn validation_preserves_wrapped_resource_errors() {
        const WRAPPER: &str = r#"
            globalThis.Webflare = {
                validateThemeBundle([[name, message]]) {
                    const cause = new Error("wrapper", { cause: {name, message} });
                    throw Object.assign(new Error("invalid", { cause }), {
                        name: "ThemeBundleError", code: "invalid-source"
                    });
                }
            };
        "#;
        let categories = Categories::from([(Family::Bundle, vec!["invalid-source"])]);
        let engine = Engine::new(RuntimeLimits::default(), categories).unwrap();
        engine.execute(|ctx| ctx.eval::<(), _>(WRAPPER)).unwrap();
        let renderer = Renderer { engine };
        for (name, message, expected) in [
            ("InternalError", "out of memory", "renderer-memory-limit"),
            ("InternalError", "stack overflow", "renderer-stack-limit"),
            (
                "RangeError",
                "Maximum call stack size exceeded",
                "renderer-stack-limit",
            ),
            ("InternalError", "interrupted", "renderer-timeout"),
            ("Error", "out of memory", "invalid-source"),
        ] {
            let entry = BundleEntry {
                path: name.into(),
                data: BundleData::Text(message.into()),
            };
            let error = renderer.validate_theme_bundle(&[entry], None).unwrap_err();
            assert_eq!(error.code, expected, "{error:?}");
        }
    }

    #[test]
    fn recursion_hits_the_js_stack_limit() {
        assert_limit(
            RuntimeLimits {
                max_stack_size_bytes: 128 * 1024,
                ..RuntimeLimits::default()
            },
            "function recurse() { return 1 + recurse(); } recurse()",
            "renderer-stack-limit",
        );
    }

    #[test]
    fn large_allocation_hits_the_js_memory_limit() {
        assert_limit(
            RuntimeLimits {
                memory_limit_bytes: 1024 * 1024,
                ..RuntimeLimits::default()
            },
            "new Uint8Array(8 * 1024 * 1024)",
            "renderer-memory-limit",
        );
    }
}
