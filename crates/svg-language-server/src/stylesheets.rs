use std::{
    collections::HashMap,
    fs, io,
    io::Read as _,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use tower_lsp_server::ls_types::{GotoDefinitionResponse, Location, Uri};
use url::Url;

#[derive(Clone)]
pub struct CachedStylesheet {
    pub uri: Uri,
    pub source: String,
    pub class_definitions: Vec<svg_references::NamedSpan>,
    pub custom_property_definitions: Vec<svg_references::NamedSpan>,
}

#[derive(Clone)]
pub struct ClassDefinitionHover {
    pub uri: Uri,
    pub source: String,
    pub definition: svg_references::NamedSpan,
}

impl ClassDefinitionHover {
    pub const fn new(uri: Uri, source: String, definition: svg_references::NamedSpan) -> Self {
        Self {
            uri,
            source,
            definition,
        }
    }
}

#[derive(Clone)]
pub struct CustomPropertyDefinitionHover {
    pub uri: Uri,
    pub source: String,
    pub definition: svg_references::NamedSpan,
}

impl CustomPropertyDefinitionHover {
    pub const fn new(uri: Uri, source: String, definition: svg_references::NamedSpan) -> Self {
        Self {
            uri,
            source,
            definition,
        }
    }
}

pub fn class_definition_hovers_from_stylesheet(
    uri: &Uri,
    source: &str,
    target_class: &str,
) -> Vec<ClassDefinitionHover> {
    svg_references::collect_class_definitions_from_stylesheet(source, 0, 0)
        .into_iter()
        .filter(|definition| definition.name == target_class)
        .map(|definition| ClassDefinitionHover::new(uri.clone(), source.to_owned(), definition))
        .collect()
}

pub fn custom_property_definition_hovers_from_stylesheet(
    uri: &Uri,
    source: &str,
    target_property: &str,
) -> Vec<CustomPropertyDefinitionHover> {
    svg_references::collect_custom_property_definitions_from_stylesheet(source, 0, 0)
        .into_iter()
        .filter(|definition| definition.name == target_property)
        .map(|definition| {
            CustomPropertyDefinitionHover::new(uri.clone(), source.to_owned(), definition)
        })
        .collect()
}

pub fn definition_response_from_locations(
    mut locations: Vec<Location>,
) -> Option<GotoDefinitionResponse> {
    if locations.is_empty() {
        return None;
    }
    if locations.len() == 1 {
        return Some(GotoDefinitionResponse::Scalar(locations.remove(0)));
    }
    Some(GotoDefinitionResponse::Array(locations))
}

fn parse_stylesheet(uri: Uri, source: String) -> CachedStylesheet {
    let class_definitions =
        svg_references::collect_class_definitions_from_stylesheet(&source, 0, 0);
    let custom_property_definitions =
        svg_references::collect_custom_property_definitions_from_stylesheet(&source, 0, 0);
    CachedStylesheet {
        uri,
        source,
        class_definitions,
        custom_property_definitions,
    }
}

pub fn resolve_stylesheet_url(base_uri: &Uri, href: &str) -> Option<Url> {
    if let Ok(url) = Url::parse(href) {
        return Some(url);
    }

    let base = Url::parse(base_uri.as_str())
        .map_err(
            |err| tracing::warn!(uri = base_uri.as_str(), error = %err, "malformed document URI"),
        )
        .ok()?;
    base.join(href)
        .map_err(|err| tracing::warn!(href, error = %err, "failed to resolve stylesheet URL"))
        .ok()
}

pub fn resolve_file_stylesheet(url: &Url) -> Option<CachedStylesheet> {
    let path = url.to_file_path().ok()?;
    let source = fs::read_to_string(&path)
        .map_err(
            |err| tracing::warn!(path = %path.display(), error = %err, "failed to read stylesheet"),
        )
        .ok()?;
    let uri = url.as_str().parse().ok()?;
    Some(parse_stylesheet(uri, source))
}

const MAX_STYLESHEET_BYTES: usize = 2 * 1024 * 1024;
const MAX_REMOTE_STYLESHEETS: usize = 32;
const REMOTE_STYLESHEET_TTL: Duration = Duration::from_mins(5);

struct CachedRemote {
    stylesheet: CachedStylesheet,
    expires_at: Instant,
}

type RemoteFetch = Arc<OnceLock<Option<CachedRemote>>>;

#[derive(Clone, Default)]
pub struct StylesheetCache(Arc<Mutex<HashMap<String, RemoteFetch>>>);

impl StylesheetCache {
    fn slot(&self, key: &str, now: Instant) -> Option<RemoteFetch> {
        let mut entries = self.0.lock().ok()?;
        // A missing result means a fetch is still in flight.
        entries.retain(|_, entry| {
            entry.get().is_none_or(|result| {
                result
                    .as_ref()
                    .is_some_and(|cached| cached.expires_at > now)
            })
        });
        if let Some(entry) = entries.get(key) {
            return Some(Arc::clone(entry));
        }
        if entries.len() == MAX_REMOTE_STYLESHEETS {
            let oldest = entries
                .iter()
                .filter_map(|(key, entry)| Some((key, entry.get()?.as_ref()?.expires_at)))
                .min_by_key(|(_, expiry)| *expiry)?
                .0
                .clone();
            entries.remove(&oldest);
        }
        let entry = Arc::new(OnceLock::new());
        entries.insert(key.to_owned(), Arc::clone(&entry));
        drop(entries);
        Some(entry)
    }

    fn get_or_fetch(
        &self,
        key: &str,
        fetch: impl FnOnce() -> Option<CachedStylesheet>,
    ) -> Option<CachedStylesheet> {
        let slot = self.slot(key, Instant::now())?;
        if let Some(cached) = slot.get_or_init(|| {
            fetch().map(|stylesheet| CachedRemote {
                stylesheet,
                expires_at: Instant::now() + REMOTE_STYLESHEET_TTL,
            })
        }) {
            return Some(cached.stylesheet.clone());
        }
        if let Ok(mut entries) = self.0.lock()
            && entries
                .get(key)
                .is_some_and(|current| Arc::ptr_eq(current, &slot))
        {
            entries.remove(key);
        }
        None
    }
}

fn read_remote_stylesheet_body(reader: impl io::Read) -> io::Result<String> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_STYLESHEET_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_STYLESHEET_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "stylesheet exceeds 2 MiB",
        ));
    }
    String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn resolve_remote_stylesheet(cache: &StylesheetCache, url: &Url) -> Option<CachedStylesheet> {
    let stylesheet_url = url.as_str();
    cache.get_or_fetch(stylesheet_url, || {
        let agent = crate::http::agent(Duration::from_secs(10));
        let mut response = agent
            .get(stylesheet_url)
            .call()
            .map_err(
                |err| tracing::warn!(url = stylesheet_url, error = %err, "stylesheet fetch failed"),
            )
            .ok()?;
        let source = read_remote_stylesheet_body(response.body_mut().as_reader())
            .map_err(|err| tracing::warn!(url = stylesheet_url, error = %err, "failed to read stylesheet body"))
            .ok()?;
        let uri = stylesheet_url.parse().ok()?;
        Some(parse_stylesheet(uri, source))
    })
}

pub fn resolve_external_stylesheet(
    cache: &StylesheetCache,
    base_uri: &Uri,
    href: &str,
) -> Option<(CachedStylesheet, bool)> {
    let url = resolve_stylesheet_url(base_uri, href)?;
    match url.scheme() {
        "file" => resolve_file_stylesheet(&url).map(|sheet| (sheet, false)),
        "http" | "https" => resolve_remote_stylesheet(cache, &url).map(|sheet| (sheet, true)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = std::result::Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn stylesheet_body_rejects_bodies_above_the_limit() -> TestResult {
        let bytes = vec![b'a'; MAX_STYLESHEET_BYTES + 1];
        assert_eq!(
            read_remote_stylesheet_body(&bytes[..MAX_STYLESHEET_BYTES])?.len(),
            MAX_STYLESHEET_BYTES
        );
        assert!(matches!(
            read_remote_stylesheet_body(bytes.as_slice()),
            Err(error) if error.kind() == io::ErrorKind::InvalidData
        ));
        Ok(())
    }

    fn remote_sheet() -> Option<CachedStylesheet> {
        let uri = "https://example.com/style.css".parse().ok()?;
        Some(parse_stylesheet(uri, ".example {}".to_owned()))
    }

    #[test]
    fn cache_drops_failed_fetches_and_expires_successful_ones() -> TestResult {
        let cache = StylesheetCache::default();
        assert!(cache.get_or_fetch("style.css", || None).is_none());
        assert!(cache.0.lock().map_err(|_| "cache poisoned")?.is_empty());
        assert!(cache.get_or_fetch("style.css", remote_sheet).is_some());
        assert!(
            cache
                .get_or_fetch("style.css", || panic!("cache miss"))
                .is_some()
        );

        let entry = cache
            .slot("style.css", Instant::now() + REMOTE_STYLESHEET_TTL)
            .ok_or("expired entry can be replaced")?;
        assert!(entry.get().is_none());
        Ok(())
    }

    #[test]
    fn concurrent_cache_misses_share_one_fetch() -> TestResult {
        let cache = StylesheetCache::default();
        std::thread::scope(|scope| -> TestResult {
            let (started, wait_for_start) = std::sync::mpsc::channel();
            let (finish, wait_to_finish) = std::sync::mpsc::channel();
            let fetch = scope.spawn(|| {
                cache.get_or_fetch("style.css", move || {
                    started.send(()).ok()?;
                    wait_to_finish.recv_timeout(Duration::from_secs(5)).ok()?;
                    remote_sheet()
                })
            });
            wait_for_start.recv_timeout(Duration::from_secs(5))?;
            let slot = cache
                .slot("style.css", Instant::now())
                .ok_or("in-flight slot")?;
            let waiter =
                scope.spawn(|| cache.get_or_fetch("style.css", || panic!("duplicate fetch")));
            // The map, this test, and both requests hold the same slot.
            let deadline = Instant::now() + Duration::from_secs(3);
            while Arc::strong_count(&slot) < 4 && Instant::now() < deadline {
                std::thread::yield_now();
            }
            let shared = Arc::strong_count(&slot) == 4;
            finish.send(())?;
            assert!(fetch.join().map_err(|_| "fetch panicked")?.is_some());
            assert!(waiter.join().map_err(|_| "waiter panicked")?.is_some());
            assert!(shared);
            Ok(())
        })
    }

    #[test]
    fn cache_shares_in_flight_slots_and_bounds_capacity() -> TestResult {
        let cache = StylesheetCache::default();
        let now = Instant::now();
        let first = cache.slot("style.css", now).ok_or("first slot")?;
        let second = cache.slot("style.css", now).ok_or("second slot")?;
        assert!(Arc::ptr_eq(&first, &second));

        for index in 1..MAX_REMOTE_STYLESHEETS {
            assert!(cache.slot(&format!("{index}.css"), now).is_some());
        }
        assert!(cache.slot("overflow.css", now).is_none());
        assert!(
            first
                .set(Some(CachedRemote {
                    stylesheet: remote_sheet().ok_or("fixture")?,
                    expires_at: now + REMOTE_STYLESHEET_TTL,
                }))
                .is_ok()
        );
        assert!(cache.slot("overflow.css", now).is_some());
        assert_eq!(
            cache.0.lock().map_err(|_| "cache poisoned")?.len(),
            MAX_REMOTE_STYLESHEETS
        );
        Ok(())
    }

    #[test]
    fn resolve_stylesheet_url_handles_relative_file_href() -> TestResult {
        let base: Uri = "file:///tmp/example.svg".parse()?;
        let resolved = resolve_stylesheet_url(&base, "styles/site.css").ok_or("resolved")?;

        assert_eq!(resolved.as_str(), "file:///tmp/styles/site.css");
        Ok(())
    }

    #[test]
    fn resolve_file_stylesheet_collects_class_definitions() -> TestResult {
        let temp_dir = tempfile::tempdir()?;
        let css_path = temp_dir.path().join("style.css");
        fs::write(&css_path, ".uses-color { fill: red; }")?;

        let url = Url::from_file_path(&css_path).map_err(|()| "file url")?;
        let stylesheet = resolve_file_stylesheet(&url).ok_or("stylesheet")?;

        assert_eq!(
            stylesheet
                .class_definitions
                .iter()
                .map(|definition| definition.name.as_str())
                .collect::<Vec<_>>(),
            vec!["uses-color"]
        );

        Ok(())
    }
}
