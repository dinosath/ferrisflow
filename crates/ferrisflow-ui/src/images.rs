//! Where a picture in a page comes from: a web address, a file on this machine, or a path on
//! the server that the backend turns into an address.

use ferrisflow_client::Backend;
use gpui_kit::{Img, img};
use std::path::PathBuf;

/// A picture to load.
#[derive(Debug, PartialEq, Eq)]
pub enum ImageSource {
    Url(String),
    File(PathBuf),
}

/// Works out what `src` names. Root-relative paths such as `/uploads/a.png` go through
/// `asset_url`, which the backend uses to reach the server; anything else is a file path.
pub fn image_source(src: &str, asset_url: impl Fn(&str) -> String) -> Option<ImageSource> {
    let src = src.trim();
    if src.is_empty() {
        return None;
    }
    if is_web_address(src) {
        return Some(ImageSource::Url(src.to_owned()));
    }
    if src.starts_with('/') {
        let url = asset_url(src);
        return Some(if is_web_address(&url) { ImageSource::Url(url) } else { ImageSource::File(PathBuf::from(url)) });
    }
    Some(ImageSource::File(PathBuf::from(src)))
}

fn is_web_address(text: &str) -> bool {
    text.starts_with("http://") || text.starts_with("https://")
}

/// The picture element for `src`, or `None` when there is nothing to show: no source, or a file
/// that is not on this machine.
pub fn picture(src: &str, backend: &dyn Backend) -> Option<Img> {
    match image_source(src, |path| backend.asset_url(path))? {
        ImageSource::Url(url) => Some(img(url)),
        ImageSource::File(path) => path.is_file().then(|| img(path)),
    }
}

#[cfg(test)]
mod tests {
    use super::{ImageSource, image_source};
    use std::path::PathBuf;

    fn same(path: &str) -> String {
        path.to_owned()
    }

    #[test]
    fn web_addresses_are_loaded_as_they_are() {
        assert_eq!(image_source(" https://example.test/a.png ", same), Some(ImageSource::Url("https://example.test/a.png".into())));
        assert_eq!(image_source("http://example.test/b.png", same), Some(ImageSource::Url("http://example.test/b.png".into())));
    }

    #[test]
    fn root_relative_paths_go_through_the_backend() {
        let served = |path: &str| format!("https://ferris.test{path}");
        assert_eq!(
            image_source("/uploads/a.png", served),
            Some(ImageSource::Url("https://ferris.test/uploads/a.png".into()))
        );
        // A backend that serves nothing over the web leaves a path, which is then looked up as a file.
        assert_eq!(image_source("/uploads/a.png", same), Some(ImageSource::File(PathBuf::from("/uploads/a.png"))));
    }

    #[test]
    fn other_paths_are_files_and_blank_sources_are_nothing() {
        assert_eq!(image_source("pictures/cat.png", same), Some(ImageSource::File(PathBuf::from("pictures/cat.png"))));
        assert_eq!(image_source("   ", same), None);
    }
}
