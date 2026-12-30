//! Importing and exporting data: the rows of one table, or content types with their entries.

use crate::{
    files::{self, TextFile},
    parts,
};
use ferrisflow_client::{
    Backend, TableRecords, content_transfer, plain_message,
    table_file::{self, Format},
    tables, transfer,
};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, ClickEvent, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window, div,
    component::{
        ActiveTheme as _, Disableable as _, WindowExt as _,
        alert::Alert,
        button::{Button, ButtonVariants as _},
        dialog::DialogButtonProps,
        form::Field,
        h_flex,
        input::{Textarea, TextareaState},
        menu::{DropdownMenu as _, PopupMenuItem},
        notification::NotificationType,
        switch::Switch,
        v_flex,
    },
};
use std::rc::Rc;

/// What is imported or exported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Data {
    /// The rows of one table, which `name` says in words.
    Table { table: String, name: String },
    /// The content types and their entries.
    ContentTypes,
}

impl Data {
    pub fn table(table: &str) -> Self {
        let name = tables::friendly_table_name(table.strip_prefix("public.").unwrap_or(table));
        Self::Table { table: table.to_owned(), name }
    }
}

/// How an export is written.
#[derive(Clone, Copy)]
enum Export {
    Rows(Format),
    ContentTypes { with_entries: bool },
}

/// A button called `label` whose menu exports `data` to a file.
pub fn export_button(label: &'static str, backend: Rc<dyn Backend>, data: Data) -> impl IntoElement {
    Button::new("export-data").outline().icon(IconName::Download).label(label).dropdown_caret(true).dropdown_menu(
        move |menu, _, _| {
            let choices = match data {
                Data::Table { .. } => [
                    ("All rows as JSON…", Export::Rows(Format::Json)),
                    ("All rows as CSV…", Export::Rows(Format::Csv)),
                ],
                Data::ContentTypes => [
                    ("Content types and entries…", Export::ContentTypes { with_entries: true }),
                    ("Content types only…", Export::ContentTypes { with_entries: false }),
                ],
            };
            choices.into_iter().fold(menu, |menu, (label, choice)| {
                let (backend, data) = (backend.clone(), data.clone());
                menu.item(PopupMenuItem::new(label).on_click(move |_: &ClickEvent, window, cx| {
                    export(backend.clone(), data.clone(), choice, window, cx)
                }))
            })
        },
    )
}

/// The name and the contents of the exported file.
async fn exported(backend: &dyn Backend, data: &Data, choice: Export) -> Result<(String, String), String> {
    match (data, choice) {
        (Data::Table { table, .. }, Export::Rows(format)) => {
            let records = backend.all_table_records(table).await.map_err(|error| error.message().to_owned())?;
            Ok(rows_file(table, &records, format))
        }
        (_, choice) => {
            let with_entries = matches!(choice, Export::ContentTypes { with_entries: true });
            Ok(("content-types.json".to_owned(), content_transfer::export(backend, with_entries).await?))
        }
    }
}

fn export(backend: Rc<dyn Backend>, data: Data, choice: Export, window: &mut Window, cx: &mut App) {
    save(async move { exported(&*backend, &data, choice).await }, window, cx)
}

/// Exports the rows of `records`, which are some of those in `table`.
pub fn export_rows(table: &str, records: &TableRecords, format: Format, window: &mut Window, cx: &mut App) {
    let file = rows_file(table, records, format);
    save(async move { Ok(file) }, window, cx)
}

fn rows_file(table: &str, records: &TableRecords, format: Format) -> (String, String) {
    let name = table.strip_prefix("public.").unwrap_or(table);
    (transfer::file_name(name, format.extension()), table_file::write(records, format))
}

/// Asks where to save the file, given by its name and contents, and says how that went.
fn save(file: impl Future<Output = Result<(String, String), String>> + 'static, window: &mut Window, cx: &mut App) {
    window
        .spawn(cx, async move |cx| {
            let saved = match file.await {
                Ok((name, text)) => files::save(&name, text, cx).await,
                Err(reason) => Err(plain_message(&reason)),
            };
            let note = match saved {
                Ok(Some(name)) => (NotificationType::Success, format!("Exported to {name}.")),
                Ok(None) => return,
                Err(reason) => (NotificationType::Error, format!("Couldn’t export. {reason}")),
            };
            cx.update(|window, cx| window.push_notification(note, cx)).ok();
        })
        .detach();
}

/// Emitted when an import wrote something, so the screen behind the dialog can refresh.
pub struct Imported;

impl EventEmitter<Imported> for ImportForm {}

/// The body of the import dialog. It stays open, with the reason, when an import is refused.
pub struct ImportForm {
    backend: Rc<dyn Backend>,
    data: Data,
    pasted: Entity<TextareaState>,
    /// A chosen file is kept here and not shown in the text field, which a large one would stall.
    file: Option<TextFile>,
    replace: bool,
    busy: bool,
    error: Option<SharedString>,
}

/// Open the import dialog. The form comes back so the caller can react to [`Imported`].
pub fn open_import(backend: Rc<dyn Backend>, data: Data, window: &mut Window, cx: &mut App) -> Entity<ImportForm> {
    let title = match &data {
        Data::Table { name, .. } => format!("Import into {name}"),
        Data::ContentTypes => "Import content types".to_owned(),
    };
    let form = cx.new(|cx| ImportForm {
        backend,
        data,
        pasted: cx.new(|cx| TextareaState::new(window, cx).rows(8)),
        file: None,
        replace: false,
        busy: false,
        error: None,
    });
    let shown = form.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        let (submitted, cancelled) = (shown.clone(), shown.clone());
        dialog
            .title(title.clone())
            .w(gpui_kit::px(576.))
            .child(shown.clone())
            .button_props(DialogButtonProps::default().ok_text("Import"))
            .footer(parts::confirm_footer("Import"))
            // A finished import closes the dialog itself.
            .on_ok(move |_, window, cx| {
                submitted.update(cx, |form, cx| form.submit(window, cx));
                false
            })
            // What is being written can't be taken back, so its outcome has to be seen.
            .on_cancel(move |_, _, cx| !cancelled.read(cx).busy)
    });
    form
}

impl ImportForm {
    fn choose_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = cx.entity();
        files::choose(window, cx, move |file, _, cx| {
            form.update(cx, |form, cx| {
                match file {
                    Ok(file) => {
                        form.file = Some(file);
                        form.error = None;
                    }
                    Err(reason) => form.error = Some(format!("Couldn’t read that file. {reason}").into()),
                }
                cx.notify();
            })
        });
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let raw = match &self.file {
            Some(file) => file.text.clone(),
            None => self.pasted.read(cx).value().to_string(),
        };
        self.busy = true;
        self.error = None;
        cx.notify();
        let (backend, data, replace) = (self.backend.clone(), self.data.clone(), self.replace);
        cx.spawn_in(window, async move |this, cx| {
            let result = import(&*backend, &data, &raw, replace).await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(summary) => {
                        cx.emit(Imported);
                        window.close_dialog(cx);
                        window.push_notification((NotificationType::Success, summary), cx);
                    }
                    Err(reason) => this.error = Some(plain_message(&reason).into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

async fn import(backend: &dyn Backend, data: &Data, raw: &str, replace: bool) -> Result<String, String> {
    match data {
        Data::Table { table, .. } => {
            let rows = table_file::parse(raw)?;
            let done = backend.import_table_records(table, &rows, replace).await;
            done.map(|done| table_file::summary(&done)).map_err(|error| error.message().to_owned())
        }
        Data::ContentTypes => {
            let file = content_transfer::parse(raw)?;
            content_transfer::import(backend, &file, replace).await.map(|done| done.summary())
        }
    }
}

impl Render for ImportForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let (help, label) = match self.data {
            Data::Table { .. } => (
                "Use a JSON list of rows, or a CSV file whose first line names the columns.",
                "Or paste the rows (JSON or CSV)",
            ),
            Data::ContentTypes => {
                ("Use a file exported from the Content types page, with or without entries.", "Or paste its contents (JSON)")
            }
        };
        let chosen = self.file.as_ref().map(|file| file.name.clone());
        v_flex()
            .gap_4()
            .child(div().text_color(muted).child(help))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("choose-data-file")
                            .outline()
                            .icon(IconName::Upload)
                            .label("Choose a file…")
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.choose_file(window, cx))),
                    )
                    .when_some(chosen.clone(), |row, name| {
                        row.child(div().min_w_0().truncate().child(name.clone()).test_text(name)).child(
                            Button::new("remove-data-file")
                                .ghost()
                                .icon(IconName::X)
                                .tooltip("Remove the file")
                                .disabled(self.busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.file = None;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .when(chosen.is_none(), |column| {
                column.child(
                    Field::new()
                        .label(label)
                        .child(Textarea::new(&self.pasted).disabled(self.busy).aria_label("Data to import")),
                )
            })
            .child(
                Switch::new("replace-stored")
                    .label("Replace stored rows that have the same ID")
                    .checked(self.replace)
                    .disabled(self.busy)
                    .on_change(cx.listener(|this, checked, _, cx| {
                        this.replace = *checked;
                        cx.notify();
                    })),
            )
            .when(self.busy, |column| {
                column.child(div().text_color(muted).child("Importing…").test_text("Importing…"))
            })
            .when_some(self.error.clone(), |column, reason| {
                // Recorded so the end-to-end tests can read the reason.
                let shown = Alert::error("import-error", reason.clone()).title("Couldn’t import");
                column.child(div().child(shown).test_text(reason))
            })
    }
}
