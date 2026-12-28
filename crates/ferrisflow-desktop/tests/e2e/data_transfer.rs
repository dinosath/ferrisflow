use crate::harness::Ui;
use gpui_kit::TestAppContext;
use std::path::Path;

const CONTENT: &str = r#"{"contentTypes":[{"uid":"article","display_name":"Article","schema":{"fields":[{"name":"title","label":"Title","type":"text","required":true},{"name":"pages","label":"Pages","type":"integer"}]}}],"entries":{"article":[{"id":1,"title":"Dune","pages":412}]}}"#;

/// Import the Article type and its one entry on the Content types page.
fn import_articles(ui: &mut Ui) {
    ui.go("Content types");
    ui.click("Import…");
    ui.fill("Data to import", CONTENT);
    ui.click("Import");
    ui.wait_until_gone("Data to import");
    ui.wait_for_label("Article");
}

/// Pick `item` from the menu of the `button` and save to `path`.
fn export_to(ui: &mut Ui, button: &str, item: &str, path: &Path) -> String {
    ui.click(button);
    ui.click(item);
    ui.wait_until("the save dialog", |ui| ui.cx.did_prompt_for_new_path());
    ui.cx.simulate_new_path_selection(|_| Some(path.to_owned()));
    ui.wait_until("the file", |_| path.exists());
    std::fs::read_to_string(path).unwrap()
}

/// Whether some text on screen contains `part`.
fn shows_part(ui: &mut Ui, part: &str) -> bool {
    ui.settle();
    ui.with(|window, _| {
        gpui_kit::base::test_support::texts(window).iter().any(|shown| shown.visible() && shown.text().contains(part))
    })
}

#[gpui_kit::test]
async fn content_types_are_imported_with_their_entries_and_exported_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let mut ui = Ui::start(cx).await;
    import_articles(&mut ui);

    let text = export_to(&mut ui, "Export", "Content types and entries…", &dir.path().join("all.json"));
    let exported: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(exported, serde_json::from_str::<serde_json::Value>(CONTENT).unwrap());
    let text = export_to(&mut ui, "Export", "Content types only…", &dir.path().join("types.json"));
    assert!(text.contains("article") && !text.contains("Dune"), "{text}");
}

#[gpui_kit::test]
async fn a_refused_import_keeps_the_dialog_open_and_says_why(cx: &mut TestAppContext) {
    let mut ui = Ui::start(cx).await;
    ui.go("Content types");
    ui.click("Import…");
    ui.click("Import");
    ui.wait_until("the reason", |ui| shows_part(ui, "Choose a file"));
    ui.fill("Data to import", "title,pages");
    ui.click("Import");
    ui.wait_until("the reason", |ui| shows_part(ui, "valid JSON"));
    assert!(ui.has("Data to import"));
    ui.click("Cancel");
    ui.wait_until_gone("Data to import");
}

#[gpui_kit::test]
async fn a_content_type_imports_and_exports_its_entries(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let mut ui = Ui::start(cx).await;
    import_articles(&mut ui);
    ui.click("Article");
    ui.wait_for_label("Export type plugin");

    let source = dir.path().join("more.csv");
    std::fs::write(&source, "title,pages\n\"Emma, a novel\",474\n").unwrap();
    ui.click("Import entries…");
    ui.click("Choose a file…");
    ui.cx.simulate_path_prompt_response(|_| Some(vec![source.clone()]));
    ui.wait_for_text("more.csv");
    ui.click("Import");
    ui.wait_until_gone("Choose a file…");

    let text = export_to(&mut ui, "Export entries", "All rows as CSV…", &dir.path().join("article.csv"));
    assert_eq!(text, "id,title,pages\r\n1,Dune,412\r\n2,\"Emma, a novel\",474\r\n");
}

#[gpui_kit::test]
async fn the_data_page_imports_into_the_selected_table(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let mut ui = Ui::start(cx).await;
    import_articles(&mut ui);
    ui.go("Data");
    ui.wait_for_label("Board");
    assert!(!ui.has("Import…"), "workflows have an import of their own");
    ui.click_text("Article");
    ui.wait_for_label("Show record 1");

    // A stored row stays, unless the person asks to replace it.
    let newer = r#"[{"id":1,"title":"Dune Messiah"},{"id":2,"title":"Emma"}]"#;
    ui.click("Import…");
    ui.fill("Data to import", newer);
    ui.click("Import");
    ui.wait_for_label("Show record 2");
    let text = export_to(&mut ui, "Export", "All rows as JSON…", &dir.path().join("kept.json"));
    assert!(text.contains("\"Dune\"") && text.contains("Emma"), "{text}");

    ui.click("Import…");
    ui.fill("Data to import", newer);
    ui.click("Replace stored rows that have the same ID");
    ui.click("Import");
    ui.wait_until_gone("Data to import");
    let text = export_to(&mut ui, "Export", "All rows as JSON…", &dir.path().join("replaced.json"));
    assert!(text.contains("Dune Messiah") && text.contains("412"), "{text}");

    // One bad row keeps the good one out too.
    ui.click("Import…");
    ui.fill("Data to import", r#"[{"title":"Fine"},{"title":"Bad","pages":"many"}]"#);
    ui.click("Import");
    ui.wait_until("the reason", |ui| shows_part(ui, "Row 2: “pages” needs a whole number"));
    ui.click("Cancel");
    ui.wait_until_gone("Data to import");
    assert!(!ui.has("Show record 3"));
}
