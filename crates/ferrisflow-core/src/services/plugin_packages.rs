//! Plugin packages: parsing, validating, fetching and resolving the dependencies of
//! a plugin bundle before it is stored. Every front end installs through here, so
//! the rules (size limits, safe paths, HTTPS-only public URLs) apply everywhere.

use crate::{CoreError, CoreResult};
use sea_orm::Set;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    net::{IpAddr, SocketAddr},
};

fn bad_request(message: impl ToString) -> CoreError {
    CoreError::Invalid(message.to_string())
}
fn too_large(message: impl ToString) -> CoreError {
    CoreError::TooLarge(message.to_string())
}
fn unprocessable(message: impl ToString) -> CoreError {
    CoreError::Unprocessable(message.to_string())
}
fn upstream(message: impl ToString) -> CoreError {
    CoreError::Upstream(message.to_string())
}

#[derive(Clone, Debug)]
pub struct NormalizedPackage {
    pub uid: String,
    pub name: String,
    pub version: String,
    pub description: Option<String>,
    pub manifest: Value,
    pub files: BTreeMap<String, Value>,
}

pub fn package_from_value(input: Value) -> CoreResult<NormalizedPackage> {
    let outer = input
        .as_object()
        .ok_or_else(|| bad_request("Plugin package must be a JSON object"))?;
    let files: BTreeMap<String, Value> = outer
        .get("files")
        .and_then(Value::as_object)
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    if files.len() > 100 {
        return Err(too_large("A plugin bundle may contain at most 100 files",
        ));
    }
    let bytes = serde_json::to_vec(&input).map_err(|e| bad_request(e))?.len();
    if bytes > 2 * 1024 * 1024 {
        return Err(too_large("Plugin package exceeds 2 MiB"));
    }
    for path in files.keys() {
        validate_file_path(path)?;
    }

    let manifest = if let Some(manifest) = outer.get("manifest") {
        manifest.clone()
    } else if let Some(entry) = outer.get("entry").and_then(Value::as_str) {
        let entry = safe_file_path(entry)?;
        let raw = files.get(&entry).ok_or_else(|| {
            bad_request(format!("Entry file '{entry}' is missing"))
        })?;
        parse_file_value(raw)?
    } else {
        let mut manifest = outer.clone();
        manifest.remove("files");
        manifest.remove("source_url");
        manifest.remove("sourceUrl");
        Value::Object(manifest)
    };
    validate_manifest(&manifest, &files)?;
    let meta = manifest.get("plugin").filter(|v| v.is_object()).unwrap_or(&manifest);
    let uid = meta
        .get("id")
        .or_else(|| meta.get("uid"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let name = meta.get("name").and_then(Value::as_str).unwrap_or_default().trim().to_owned();
    let version = meta.get("version").and_then(Value::as_str).unwrap_or("0.1.0").to_owned();
    let description = meta.get("description").and_then(Value::as_str).map(str::to_owned);
    Ok(NormalizedPackage { uid, name, version, description, manifest, files })
}

fn validate_manifest(manifest: &Value, files: &BTreeMap<String, Value>) -> CoreResult<()> {
    if !manifest.is_object() {
        return Err(bad_request("Plugin manifest must be a JSON object"));
    }
    let meta = manifest.get("plugin").filter(|v| v.is_object()).unwrap_or(manifest);
    let id = meta.get("id").or_else(|| meta.get("uid")).and_then(Value::as_str).unwrap_or_default();
    if id.is_empty()
        || id.len() > 96
        || !id.split('.').all(|part| {
            !part.is_empty()
                && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
    {
        return Err(bad_request("Plugin id must use letters, numbers, dots, dashes, or underscores",
        ));
    }
    if meta.get("name").and_then(Value::as_str).is_none_or(|s| s.trim().is_empty()) {
        return Err(bad_request("Plugin name is required"));
    }
    for key in
        ["workflows", "menuItems", "menu_items", "views", "pages", "widgets", "themes", "resources", "resourceTypes"]
    {
        if manifest.get(key).is_some_and(|v| !v.is_array()) {
            return Err(bad_request(format!("'{key}' must be an array")));
        }
    }
    super::public::Visibility::validate(manifest, "Plugin")?;
    super::public::Visibility::validate(meta, "Plugin")?;
    for (key, what) in [("pages", "Page"), ("views", "View")] {
        for item in manifest.get(key).and_then(Value::as_array).into_iter().flatten() {
            super::public::Visibility::validate(item, what)?;
        }
    }
    let menu_items = manifest.get("menuItems").or_else(|| manifest.get("menu_items"));
    if let Some(items) = menu_items.and_then(Value::as_array) {
        for item in items {
            if item.get("$file").is_some() {
                continue;
            }
            if item.get("label").and_then(Value::as_str).is_none_or(|label| label.trim().is_empty())
            {
                return Err(bad_request("Menu items require a label"));
            }
            let path = item
                .get("path")
                .or_else(|| item.get("href"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !(path.starts_with('/') || path.starts_with("https://")) {
                return Err(bad_request("Menu item paths must be app-relative or HTTPS URLs",
                ));
            }
        }
    }
    if let Some(database) = manifest.get("database") {
        if !database.is_object() {
            return Err(bad_request("'database' must be an object"));
        }
        for key in ["contentTypes", "content_types", "tables"] {
            if database.get(key).is_some_and(|v| !v.is_array()) {
                return Err(bad_request(format!("database.{key} must be an array"),
                ));
            }
        }
    }
    let refs = manifest.get("plugins").or_else(|| manifest.get("requires"));
    if let Some(refs) = refs {
        let refs = refs.as_array().ok_or_else(|| {
            bad_request("'plugins' must be an array of plugin references")
        })?;
        for reference in refs {
            let object = reference.as_object().ok_or_else(|| {
                bad_request("Plugin references must be objects with a 'url' or 'file'",
                )
            })?;
            let url = object.get("url").and_then(Value::as_str);
            let file = object.get("file").and_then(Value::as_str);
            if url.is_some() == file.is_some() {
                return Err(bad_request("Each plugin reference must contain exactly one of 'url' or 'file'",
                ));
            }
            if let Some(url) = url {
                validate_remote_url(url)?;
            }
            if let Some(file) = file {
                let path = safe_file_path(file)?;
                if !files.contains_key(&path) {
                    return Err(bad_request(format!("Plugin reference file '{path}' is missing from this bundle"),
                    ));
                }
            }
        }
    }
    for (key, values) in [
        ("workflows", manifest.get("workflows")),
        ("menuItems", manifest.get("menuItems").or_else(|| manifest.get("menu_items"))),
        ("views", manifest.get("views")),
        ("pages", manifest.get("pages")),
        ("widgets", manifest.get("widgets")),
        ("themes", manifest.get("themes")),
        (
            "database.contentTypes",
            manifest
                .get("database")
                .and_then(|db| db.get("contentTypes").or_else(|| db.get("content_types"))),
        ),
    ] {
        if let Some(items) = values.and_then(Value::as_array) {
            for item in items {
                if !item.is_object() && !item.get("$file").is_some() {
                    return Err(bad_request(format!("Every {key} entry must be an object or file reference"),
                    ));
                }
                if let Some(path) = item.get("$file").and_then(Value::as_str) {
                    let path = safe_file_path(path)?;
                    if !files.contains_key(&path) {
                        return Err(bad_request(format!("Referenced file '{path}' is missing"),
                        ));
                    }
                }
                if key == "workflows" && item.get("$file").is_none() {
                    let raw = serde_json::to_string(item)
                        .map_err(|e| bad_request(e))?;
                    crate::ows::normalize_ows_json(&raw).map_err(|reason| {
                        unprocessable(format!("Plugin workflow is not a valid OWS workflow: {reason}"),
                        )
                    })?;
                }
            }
        }
    }
    validate_page_documents(manifest)
}

/// Checks the typed pages and the widgets of a manifest, so a plugin that would show an error instead of
/// a page is refused when it is installed. Pages that name a view, and older documents, are left alone.
/// Entries that are still a file reference are checked once the file is in the manifest.
fn validate_page_documents(manifest: &Value) -> CoreResult<()> {
    let entries = |key: &str| {
        manifest.get(key).and_then(Value::as_array).into_iter().flatten().filter(|item| item.get("$file").is_none())
    };
    let mut ids = std::collections::HashSet::new();
    for page in entries("pages").filter(|page| gpui_kit_json::PageDocument::is_page(page)) {
        let id = page["id"].as_str().unwrap_or_default();
        if !ids.insert(id) {
            return Err(bad_request(format!("Two pages have the id “{id}”")));
        }
        gpui_kit_json::PageDocument::from_json(page.clone())
            .map_err(|error| bad_request(format!("Page “{id}” cannot be used: {error}")))?;
    }
    for widget in entries("widgets") {
        gpui_kit_json::WidgetTemplate::from_json(widget.clone()).map_err(bad_request)?;
    }
    Ok(())
}

fn validate_file_path(path: &str) -> CoreResult<()> {
    safe_file_path(path).map(|_| ())
}
fn safe_file_path(path: &str) -> CoreResult<String> {
    let normalized = path.trim().replace('\\', "/");
    if normalized.is_empty()
        || normalized.starts_with('/')
        || normalized.split('/').any(|part| part == ".." || part.is_empty())
    {
        return Err(bad_request("Plugin file paths must be relative and cannot traverse parent folders",
        ));
    }
    Ok(normalized)
}
fn parse_file_value(value: &Value) -> CoreResult<Value> {
    if let Some(text) = value.as_str() {
        serde_json::from_str(text).map_err(|e| {
            bad_request(format!("Plugin file is not valid JSON: {e}"))
        })
    } else {
        Ok(value.clone())
    }
}
fn validate_remote_url(raw: &str) -> CoreResult<url::Url> {
    validate_remote_url_for(raw, "Plugin")
}

/// `what` names the thing being fetched in error messages, such as "Plugin" or "Workflow".
fn validate_remote_url_for(raw: &str, what: &str) -> CoreResult<url::Url> {
    let parsed = url::Url::parse(raw)
        .map_err(|_| bad_request(format!("{what} URL is invalid")))?;
    if parsed.scheme() != "https"
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(bad_request(format!("{what} URLs must use HTTPS and cannot contain credentials")));
    }
    // `Host` parses IPv6 literals, which `host_str` keeps wrapped in brackets.
    match parsed.host() {
        Some(url::Host::Domain(host)) => {
            if host.eq_ignore_ascii_case("localhost")
                || host.ends_with(".localhost")
                || host.ends_with(".local")
            {
                return Err(bad_request(format!("{what} URLs cannot target local hosts")));
            }
        }
        Some(url::Host::Ipv4(ip)) if !is_public_ip(IpAddr::V4(ip)) => {
            return Err(bad_request(format!("{what} URLs cannot target private or reserved IP addresses")));
        }
        Some(url::Host::Ipv6(ip)) if !is_public_ip(IpAddr::V6(ip)) => {
            return Err(bad_request(format!("{what} URLs cannot target private or reserved IP addresses")));
        }
        Some(_) => {}
        None => return Err(bad_request(format!("{what} URLs must name a host"))),
    }
    Ok(parsed)
}
fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, _, _] = ip.octets();
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_broadcast()
                || ip.is_unspecified()
                || ip.is_multicast()
                || a == 0
                || a >= 224
                || (a == 100 && (64..=127).contains(&b))
                || (a == 198 && (b == 18 || b == 19 || b == 51))
                || (a == 203 && b == 0 && ip.octets()[2] == 113)
                || (a == 192 && (b == 0 || b == 88)))
        }
        IpAddr::V6(ip) => {
            if let Some(mapped) = ip.to_ipv4_mapped() {
                return is_public_ip(IpAddr::V4(mapped));
            }
            let segments = ip.segments();
            let globally_routable_prefix = segments[0] & 0xe000 == 0x2000;
            !(ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || !globally_routable_prefix
                || (segments[0] & 0xfe00) == 0xfc00
                || (segments[0] & 0xffc0) == 0xfe80
                || (segments[0] == 0x2001 && (segments[1] == 0 || segments[1] == 0x0db8))
                || segments[0] == 0x2002
                || segments[0] == 0x3fff)
        }
    }
}

pub async fn fetch_remote_package(raw: &str) -> CoreResult<Value> {
    let text = fetch_remote_text(raw, "Plugin").await?;
    serde_json::from_str(&text).map_err(|e| upstream(format!("Remote plugin is not valid JSON: {e}")))
}

/// Fetches a document over HTTPS, refusing private addresses, redirects and anything over 2 MiB.
/// `what` names the document in error messages, such as "Plugin" or "Workflow".
pub async fn fetch_remote_text(raw: &str, what: &str) -> CoreResult<String> {
    const LIMIT: usize = 2 * 1024 * 1024;
    let url = validate_remote_url_for(raw, what)?;
    let host = url.host_str().expect("validated host");
    let port = url.port_or_known_default().unwrap_or(443);
    let addresses: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|e| upstream(format!("Could not resolve the {} host: {e}", what.to_lowercase())))?
        .collect();
    if addresses.is_empty() || addresses.iter().any(|address| !is_public_ip(address.ip())) {
        return Err(bad_request(format!("{what} URL resolves to a private or reserved address")));
    }
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(15))
        .resolve_to_addrs(host, &addresses)
        .build()
        .map_err(|e| upstream(e))?;
    let response = client
        .get(url)
        .header("accept", "application/json, application/yaml, text/yaml, text/plain, */*")
        .send()
        .await
        .map_err(|e| upstream(e))?;
    if !response.status().is_success() {
        return Err(upstream(format!("{what} URL returned {}", response.status())));
    }
    if response.content_length().is_some_and(|length| length > LIMIT as u64) {
        return Err(too_large(format!("The remote {} exceeds 2 MiB", what.to_lowercase())));
    }
    let bytes = response.bytes().await.map_err(|e| upstream(e))?;
    if bytes.len() > LIMIT {
        return Err(too_large(format!("The remote {} exceeds 2 MiB", what.to_lowercase())));
    }
    String::from_utf8(bytes.to_vec()).map_err(|_| upstream(format!("The remote {} is not text", what.to_lowercase())))
}

fn expand_file_references(
    values: Vec<Value>, files: &BTreeMap<String, Value>,
) -> CoreResult<Vec<Value>> {
    let mut expanded = Vec::new();
    for value in values {
        if let Some(path) = value.get("$file").and_then(Value::as_str) {
            let path = safe_file_path(path)?;
            let file = files.get(&path).ok_or_else(|| {
                bad_request(format!("Referenced plugin file '{path}' is missing"),
                )
            })?;
            match parse_file_value(file)? {
                Value::Array(items) => expanded.extend(items),
                item => expanded.push(item),
            }
        } else {
            expanded.push(value);
        }
    }
    Ok(expanded)
}

fn expand_package_resources(
    manifest: &mut Value, files: &BTreeMap<String, Value>,
) -> CoreResult<()> {
    let root = manifest
        .as_object_mut()
        .ok_or_else(|| bad_request("Plugin manifest must be an object"))?;
    for key in
        ["workflows", "menuItems", "menu_items", "views", "pages", "widgets", "themes", "resources", "resourceTypes"]
    {
        if let Some(items) = root.get(key).and_then(Value::as_array).cloned() {
            root.insert(key.to_owned(), Value::Array(expand_file_references(items, files)?));
        }
    }
    if let Some(database) = root.get_mut("database").and_then(Value::as_object_mut) {
        for key in ["contentTypes", "content_types", "tables"] {
            if let Some(items) = database.get(key).and_then(Value::as_array).cloned() {
                database
                    .insert(key.to_owned(), Value::Array(expand_file_references(items, files)?));
            }
        }
    }
    validate_page_documents(manifest)
}

fn dependency_refs(manifest: &Value) -> Vec<Value> {
    manifest
        .get("plugins")
        .or_else(|| manifest.get("requires"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn append_items(target: &mut Value, key: &str, source: Option<&Value>) {
    let Some(items) = source.and_then(Value::as_array) else { return };
    if !target.get(key).is_some_and(Value::is_array) {
        target[key] = Value::Array(Vec::new());
    }
    if let Some(current) = target.get_mut(key).and_then(Value::as_array_mut) {
        current.extend(items.iter().cloned());
    }
}

fn merge_plugin_resources(target: &mut Value, source: &Value) {
    append_items(target, "resources", source.get("resources"));
    append_items(target, "resourceTypes", source.get("resourceTypes"));
    append_items(target, "dependencies", source.get("dependencies"));
    append_items(target, "workflows", source.get("workflows"));
    append_items(target, "views", source.get("views"));
    append_items(target, "pages", source.get("pages"));
    append_items(target, "widgets", source.get("widgets"));
    append_items(target, "themes", source.get("themes"));
    append_items(target, "menuItems", source.get("menuItems").or_else(|| source.get("menu_items")));
    if let Some(source_db) = source.get("database") {
        if !target.get("database").is_some_and(Value::is_object) {
            target["database"] = serde_json::json!({});
        }
        let target_db = target
            .get_mut("database")
            .and_then(Value::as_object_mut)
            .expect("database was initialized");
        let source_types = source_db.get("contentTypes").or_else(|| source_db.get("content_types"));
        for (key, source_value) in
            [("contentTypes", source_types), ("tables", source_db.get("tables"))]
        {
            let Some(items) = source_value.and_then(Value::as_array) else { continue };
            let list = target_db.entry(key).or_insert_with(|| Value::Array(Vec::new()));
            if let Some(list) = list.as_array_mut() {
                list.extend(items.iter().cloned());
            }
        }
    }
}

pub async fn resolve_plugin_dependencies(mut root: NormalizedPackage) -> CoreResult<NormalizedPackage> {
    expand_package_resources(&mut root.manifest, &root.files)?;
    let mut visited = std::collections::HashSet::from([root.uid.clone()]);
    let mut queue = std::collections::VecDeque::new();
    for reference in dependency_refs(&root.manifest) {
        queue.push_back((reference, root.files.clone()));
    }
    let mut loaded = 0usize;
    while let Some((reference, owner_files)) = queue.pop_front() {
        loaded += 1;
        if loaded > 32 {
            return Err(bad_request("Plugin dependency graph exceeds 32 packages",
            ));
        }
        let file_reference = reference.get("file").and_then(Value::as_str);
        let value = if let Some(url) = reference.get("url").and_then(Value::as_str) {
            fetch_remote_package(url).await?
        } else if let Some(path) = file_reference {
            let path = safe_file_path(path)?;
            parse_file_value(owner_files.get(&path).ok_or_else(|| {
                bad_request(format!("Plugin dependency file '{path}' is missing"),
                )
            })?)?
        } else {
            return Err(bad_request("Plugin reference needs a URL or file"));
        };
        let mut value = value;
        // A manifest loaded from a bundle file can refer to sibling files in
        // that same bundle. Make those files visible during package parsing,
        // since parsing validates resource references immediately.
        if file_reference.is_some() && value.get("files").is_none() {
            if let Some(object) = value.as_object_mut() {
                object.insert(
                    "files".to_owned(),
                    serde_json::to_value(&owner_files)
                        .map_err(|e| bad_request(e))?,
                );
            }
        }
        let mut child = package_from_value(value)?;
        if child.files.is_empty() && file_reference.is_some() {
            child.files = owner_files.clone();
        }
        if !visited.insert(child.uid.clone()) {
            return Err(bad_request(format!("Plugin dependency cycle or duplicate id: {}", child.uid),
            ));
        }
        expand_package_resources(&mut child.manifest, &child.files)?;
        validate_manifest(&child.manifest, &child.files)?;
        for nested in dependency_refs(&child.manifest) {
            queue.push_back((nested, child.files.clone()));
        }
        for (path, file) in &child.files {
            root.files
                .entry(format!("plugins/{}/{}", child.uid, path))
                .or_insert_with(|| file.clone());
        }
        merge_plugin_resources(&mut root.manifest, &child.manifest);
    }
    validate_manifest(&root.manifest, &root.files)?;
    Ok(root)
}

pub(super) fn active_from_package(
    package: NormalizedPackage, source_url: Option<String>,
) -> CoreResult<crate::models::plugin::ActiveModel> {
    let manifest_json =
        serde_json::to_string(&package.manifest).map_err(|e| bad_request(e))?;
    let files_json =
        serde_json::to_string(&package.files).map_err(|e| bad_request(e))?;
    let description = package.description.clone();
    Ok(crate::models::plugin::ActiveModel {
        uid: Set(package.uid),
        name: Set(package.name),
        version: Set(package.version),
        description: Set(description),
        manifest_json: Set(manifest_json),
        files_json: Set(files_json),
        source_url: Set(source_url),
        enabled: Set(true),
        ..Default::default()
    })
}


#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn manifest(id: &str) -> Value {
        json!({ "plugin": { "id": id, "name": "Sample", "version": "1.0.0" } })
    }

    #[test]
    fn accepts_a_minimal_manifest() {
        let package = package_from_value(manifest("acme.sample")).unwrap();
        assert_eq!(package.uid, "acme.sample");
        assert_eq!(package.name, "Sample");
        assert_eq!(package.version, "1.0.0");
    }

    #[test]
    fn refuses_ids_outside_the_allowed_characters() {
        for id in ["", "acme..sample", "acme/sample", "acme sample"] {
            let error = package_from_value(manifest(id)).unwrap_err();
            assert!(matches!(error, CoreError::Invalid(_)), "{id}: {error}");
        }
    }

    #[test]
    fn refuses_paths_that_leave_the_bundle() {
        assert!(safe_file_path("views/home.json").is_ok());
        for path in ["/etc/passwd", "../secret", "a/../b", "a//b", ""] {
            assert!(matches!(safe_file_path(path), Err(CoreError::Invalid(_))), "{path}");
        }
    }

    #[test]
    fn plugin_urls_must_be_public_https() {
        assert!(validate_remote_url("https://plugins.example.com/sample.json").is_ok());
        for url in [
            "http://plugins.example.com/sample.json",
            "https://user:pass@plugins.example.com/sample.json",
            "https://localhost/sample.json",
            "https://127.0.0.1/sample.json",
            "https://10.0.0.5/sample.json",
            "https://[::1]/sample.json",
        ] {
            assert!(matches!(validate_remote_url(url), Err(CoreError::Invalid(_))), "{url}");
        }
    }

    #[test]
    fn bundle_files_must_be_listed_when_referenced() {
        let mut value = manifest("acme.sample");
        value["views"] = json!([{ "$file": "views/home.json" }]);
        let error = package_from_value(value).unwrap_err();
        assert!(matches!(error, CoreError::Invalid(message) if message.contains("missing")));
    }

    #[test]
    fn themes_must_be_a_list_of_objects_and_bundle_files_must_exist() {
        let mut value = manifest("acme.sample");
        value["themes"] = json!({ "id": "x" });
        assert!(matches!(package_from_value(value), Err(CoreError::Invalid(message)) if message.contains("themes")));

        let mut value = manifest("acme.sample");
        value["themes"] = json!(["not an object"]);
        assert!(matches!(package_from_value(value), Err(CoreError::Invalid(_))));

        let mut value = manifest("acme.sample");
        value["themes"] = json!([{ "$file": "themes/harbour.json" }]);
        assert!(matches!(package_from_value(value), Err(CoreError::Invalid(message)) if message.contains("missing")));

        let mut value = manifest("acme.sample");
        value["themes"] = json!([{ "id": "harbour", "name": "Harbour" }]);
        assert!(package_from_value(value).is_ok());
    }

    #[test]
    fn typed_pages_and_widgets_are_checked_wherever_they_are_written() {
        let page = |rows: &str| {
            json!({ "schemaVersion": 2, "id": "home", "name": "Home",
                "data": [{ "id": "books", "type": "workflow", "workflow": { "namespace": "acme", "name": "books" } }],
                "root": { "id": "root", "component": "DataTable", "props": { "rows": rows } } })
        };
        let refused = |value: Value| match package_from_value(value) {
            Err(CoreError::Invalid(message)) => message,
            _ => panic!("the package should be refused"),
        };
        let mut value = manifest("acme.sample");
        value["pages"] = json!([page("{{ data.books }}"), { "id": "old", "view": "table" }]);
        value["widgets"] = json!([{ "id": "card", "root": { "id": "root", "component": "GroupBox" } }]);
        assert!(package_from_value(value.clone()).is_ok());

        value["pages"][0] = page("{{ data.films }}");
        assert!(refused(value.clone()).contains("home"));
        value["pages"] = json!([page("{{ data.books }}"), page("{{ data.books }}")]);
        assert!(refused(value.clone()).contains("Two pages"));
        value["pages"] = json!([]);
        value["widgets"][0]["root"]["component"] = json!("Script");
        assert!(refused(value).contains("card"));

        let mut value = json!({
            "manifest": manifest("acme.sample"),
            "files": { "pages/home.json": page("{{ data.films }}"), "widgets/all.json": [] },
        });
        value["manifest"]["pages"] = json!([{ "$file": "pages/home.json" }]);
        value["manifest"]["widgets"] = json!([{ "$file": "widgets/all.json" }]);
        let package = package_from_value(value).unwrap();
        let mut expanded = package.manifest.clone();
        assert!(expand_package_resources(&mut expanded, &package.files).is_err());
        assert_eq!(expanded["widgets"], json!([]));
    }

    #[test]
    fn a_theme_file_in_the_bundle_is_inlined_into_the_manifest() {
        let mut value = json!({
            "manifest": manifest("acme.sample"),
            "files": { "themes/harbour.json": { "id": "harbour", "name": "Harbour" } },
        });
        value["manifest"]["themes"] = json!([{ "$file": "themes/harbour.json" }]);
        let package = package_from_value(value).unwrap();
        let mut expanded = package.manifest.clone();
        expand_package_resources(&mut expanded, &package.files).unwrap();
        assert_eq!(expanded["themes"][0]["name"], "Harbour");
    }
}
