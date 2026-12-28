//! Saving text to a file the person chooses, and reading one they pick: through the system's
//! dialogs on a device, and through a download and a file field in the browser.

use gpui_kit::{App, AsyncWindowContext, Window};

/// A text file someone picked.
pub struct TextFile {
    pub name: String,
    pub text: String,
}

/// Save `text`, suggesting `name`. Returns the name it was saved under, or `None` when the person
/// closed the dialog.
#[cfg(not(target_family = "wasm"))]
pub async fn save(name: &str, text: String, cx: &mut AsyncWindowContext) -> Result<Option<String>, String> {
    let home = std::env::home_dir().unwrap_or_default();
    let downloads = home.join("Downloads");
    let folder = if downloads.is_dir() { downloads } else { home };
    let asked = cx
        .update(|_, cx| cx.prompt_for_new_path(&folder, Some(name)))
        .map_err(|error| error.to_string())?;
    let Some(path) = asked.await.map_err(|error| error.to_string())?.map_err(|error| error.to_string())? else {
        return Ok(None);
    };
    std::fs::write(&path, text).map_err(|error| error.to_string())?;
    Ok(Some(path.file_name().map_or_else(|| name.to_owned(), |name| name.to_string_lossy().into_owned())))
}

/// Ask for a file and hand its text to `done`, unless the person closes the dialog.
#[cfg(not(target_family = "wasm"))]
pub fn choose(
    window: &mut Window, cx: &mut App, done: impl FnOnce(Result<TextFile, String>, &mut Window, &mut App) + 'static,
) {
    let picked = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: None,
    });
    window
        .spawn(cx, async move |cx| {
            let file = match picked.await {
                Ok(Ok(Some(paths))) => match paths.first() {
                    Some(path) => std::fs::read_to_string(path).map_err(|error| error.to_string()).map(|text| TextFile {
                        name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                        text,
                    }),
                    None => return,
                },
                Ok(Err(error)) => Err(error.to_string()),
                Ok(Ok(None)) | Err(_) => return,
            };
            cx.update(|window, cx| done(file, window, cx)).ok();
        })
        .detach();
}

#[cfg(target_family = "wasm")]
pub async fn save(name: &str, text: String, cx: &mut AsyncWindowContext) -> Result<Option<String>, String> {
    let address = browser::download(name, &text).map_err(browser::reason)?;
    // The browser reads the file from this address after the click, so it cannot go right away.
    let later = cx.background_executor().timer(std::time::Duration::from_secs(30));
    wasm_bindgen_futures::spawn_local(async move {
        later.await;
        web_sys::Url::revoke_object_url(&address).ok();
    });
    Ok(Some(name.to_owned()))
}

#[cfg(target_family = "wasm")]
pub fn choose(
    window: &mut Window, cx: &mut App, done: impl FnOnce(Result<TextFile, String>, &mut Window, &mut App) + 'static,
) {
    // The field opens while the click is still being handled, or the browser refuses it.
    let field = browser::open_file_field();
    window
        .spawn(cx, async move |cx| {
            let file = match field {
                Ok(field) => browser::chosen(field).await,
                Err(error) => Err(error),
            };
            let Some(file) = file.map_err(browser::reason).transpose() else { return };
            cx.update(|window, cx| done(file, window, cx)).ok();
        })
        .detach();
}

#[cfg(target_family = "wasm")]
mod browser {
    use super::TextFile;
    use js_sys::{Array, Promise};
    use wasm_bindgen::{JsCast as _, JsValue};
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{Blob, Document, HtmlAnchorElement, HtmlInputElement, Url};

    pub fn reason(error: JsValue) -> String {
        error.dyn_ref::<js_sys::Error>().map_or_else(|| format!("{error:?}"), |error| String::from(error.message()))
    }

    fn document() -> Result<Document, JsValue> {
        web_sys::window().and_then(|window| window.document()).ok_or_else(|| JsValue::from_str("There is no page."))
    }

    /// Start the download, and return the address that serves it.
    pub fn download(name: &str, text: &str) -> Result<String, JsValue> {
        let blob = Blob::new_with_str_sequence(&Array::of1(&JsValue::from_str(text)))?;
        let address = Url::create_object_url_with_blob(&blob)?;
        let link: HtmlAnchorElement = document()?.create_element("a")?.unchecked_into();
        link.set_href(&address);
        link.set_download(name);
        link.click();
        Ok(address)
    }

    pub struct FileField {
        input: HtmlInputElement,
        answered: Promise,
    }

    pub fn open_file_field() -> Result<FileField, JsValue> {
        let input: HtmlInputElement = document()?.create_element("input")?.unchecked_into();
        input.set_type("file");
        input.set_accept(".json,.csv,.txt,application/json,text/csv");
        let answered = Promise::new(&mut |resolve, _| {
            for event in ["change", "cancel"] {
                input.add_event_listener_with_callback(event, &resolve).ok();
            }
        });
        input.click();
        Ok(FileField { input, answered })
    }

    /// The file the person chose, or `None` when they closed the dialog.
    pub async fn chosen(field: FileField) -> Result<Option<TextFile>, JsValue> {
        JsFuture::from(field.answered).await?;
        let Some(file) = field.input.files().and_then(|files| files.get(0)) else { return Ok(None) };
        let text = JsFuture::from(file.text()).await?.as_string().unwrap_or_default();
        Ok(Some(TextFile { name: file.name(), text }))
    }
}
