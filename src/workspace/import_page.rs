// Adding a CV: a PDF, Markdown or text file is dropped or chosen, read on
// the device, and its text shown to check and correct before it's saved; or
// text is pasted or written straight in. What's saved is the text as
// corrected, since facts are found in it. Once saved, an AI provider is
// asked for if none is set up; then it's shown as an AI model would be sent it, with the user's details hidden; confirmed, it's
// sent, and the facts found are saved while the page goes on. Files added
// together are taken one at a time, each asked about first in case it was
// added by mistake, as is a file imported before.

use super::parts::CONTROL;
use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use chrono::{DateTime, Local, Utc};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IconName, Root, Sizable, WindowExt, h_flex, v_flex,
};
use gpui_kit::{
    App, Context, Entity, EventEmitter, ExternalPaths, FocusHandle, Focusable, FontWeight,
    IntoElement, KeyBinding, PathPromptOptions, SharedString, Subscription, Task, Window, actions,
    div, prelude::*, px,
};
use rusqlite::{Connection, OptionalExtension};

use super::ShowFacts;
use super::ai_setup::{AiSetup, AiSetupEvent};
use super::parts::{
    call_failed, caption, notice, notify, page_title, set_up_ai_notice, text_field,
};
use super::redaction_check::{RedactionCheck, RedactionCheckEvent};
use crate::database::{Database, Error};
use crate::import::{self, Format, Warning, name};
use crate::llm::{self, Purpose};
use crate::model::DocumentId;
use crate::model::commands::{self, DocumentFile};
use crate::model::extraction::{self, Answer, Extraction};
use crate::model::redaction::{self, Identifier, Redaction};
use crate::model::settings;

const KEY_CONTEXT: &str = "ImportPage";
/// Past this, lines of text get too long to read comfortably.
pub const PAGE_MAX_WIDTH: gpui_kit::Pixels = px(760.);

actions!(import_page, [Paste, Write, Cancel, Save]);

pub fn init(cx: &mut App) {
    // A text field's own paste comes first: its key context is deeper.
    cx.bind_keys([
        KeyBinding::new("secondary-v", Paste, Some(KEY_CONTEXT)),
        KeyBinding::new("secondary-n", Write, Some(KEY_CONTEXT)),
        KeyBinding::new("escape", Cancel, Some(KEY_CONTEXT)),
        // In the text field, where its own Ctrl+Enter would add a line.
        KeyBinding::new(
            "secondary-enter",
            Save,
            Some(&format!("{KEY_CONTEXT} > Input")),
        ),
    ]);
}

pub struct ImportPage {
    database: Entity<Database>,
    step: Step,
    /// The files added with the one shown, waiting their turn.
    queue: VecDeque<PathBuf>,
    /// How many files were added together, to say which one this is.
    added: usize,
    /// Why the last file couldn't be read or saved.
    problem: Option<SharedString>,
    /// The text read, for the user to correct.
    text: Entity<TextareaState>,
    focus_handle: FocusHandle,
    /// Reading a file or saving it; replaced, the one before stops.
    task: Task<()>,
    /// The documents sent for their facts and not back yet.
    finding: Vec<DocumentId>,
}

impl Render for ImportPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.step {
            Step::Choose => self.render_choose(cx).into_any_element(),
            Step::Reading { file_name } => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(caption(format!("Reading {file_name}…"), cx))
                .into_any_element(),
            Step::Ask(file) => self.render_ask(file, cx).into_any_element(),
            Step::Confirm(read) => self.render_confirm(read, cx).into_any_element(),
            Step::SetUpAi { setup, .. } => setup.clone().into_any_element(),
            Step::Check { check, .. } => check.clone().into_any_element(),
        };
        div()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &Paste, window, cx| this.paste(window, cx)))
            .on_action(cx.listener(|this, _: &Write, window, cx| this.start_writing(window, cx)))
            .on_action(cx.listener(|this, _: &Save, window, cx| this.save(window, cx)))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| match this.step {
                Step::Choose => {}
                // Saved already; going on without AI is skipping it.
                Step::SetUpAi { .. } => this.after_ai(window, cx),
                // Saved already; the files waiting are still to come.
                Step::Check { .. } => this.next(window, cx),
                _ => this.skip_rest(window, cx),
            }))
            .size_full()
            .flex()
            .justify_center()
            .child(
                div()
                    .size_full()
                    .max_w(PAGE_MAX_WIDTH)
                    .px_6()
                    .py_5()
                    .child(content),
            )
    }
}

pub enum ImportPageEvent {
    /// A document was saved, with the name its text seemed to give, read
    /// before the user's edits.
    Saved {
        document: DocumentId,
        file_name: Option<SharedString>,
        name: Option<String>,
    },
    /// Back to choosing, with nothing left waiting.
    Finished,
}

impl EventEmitter<ImportPageEvent> for ImportPage {}

impl Focusable for ImportPage {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ImportPage {
    pub fn new(database: Entity<Database>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            database,
            step: Step::Choose,
            queue: VecDeque::new(),
            added: 0,
            problem: None,
            text: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder("Your CV, or anything else about your work.")
            }),
            focus_handle: cx.focus_handle(),
            task: Task::ready(()),
            finding: Vec::new(),
        }
    }

    /// Whether `document` was sent for its facts and isn't back yet.
    pub fn is_finding(&self, document: DocumentId) -> bool {
        self.finding.contains(&document)
    }

    /// Finds the facts in a document saved before, as one saved with no AI
    /// set up: shown first as the model would be sent it, as on import.
    pub fn find_facts(
        &mut self,
        document: DocumentId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_choosing() {
            return;
        }
        let read = self.database.read(cx).connection().query_row(
            "SELECT documents.file_name, document_texts.text FROM documents
             JOIN document_texts ON document_texts.document_id = documents.id
             WHERE documents.id = ?1",
            [document.0],
            |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, String>(1)?)),
        );
        match read {
            Ok((file_name, text)) => {
                let label = file_name.map_or("your text".into(), SharedString::from);
                let saved = Saved {
                    document,
                    label,
                    text: text.into(),
                    name: None,
                };
                self.check(saved, window, cx);
            }
            Err(error) => eprintln!("import page: couldn't read the document: {error}"),
        }
    }

    /// Whether nothing is being read, checked or saved.
    pub fn is_choosing(&self) -> bool {
        matches!(self.step, Step::Choose)
    }

    /// Asks for files with the system's file picker, and imports them.
    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import".into()),
        });
        self.task = cx.spawn_in(window, async move |this, cx| {
            let paths = match chosen.await {
                Ok(Ok(Some(paths))) => paths,
                // Cancelled, or the picker closed without an answer.
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(error)) => {
                    eprintln!("import page: the file picker failed: {error}");
                    return;
                }
            };
            if let Err(error) =
                this.update_in(cx, |this, window, cx| this.import(paths, window, cx))
            {
                eprintln!("import page: {error}");
            }
        });
    }

    /// Takes the files one at a time, from the first.
    pub(super) fn import(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        self.added = paths.len();
        self.queue = paths.into();
        self.problem = None;
        self.next(window, cx);
    }

    /// Loads the next file waiting, or goes back to choosing once there's
    /// none. A file is loaded and checked against earlier imports before
    /// its text is read.
    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // What's focused in the step is about to go, and with nothing
        // focused the page's keys, and the app's, stop working.
        if self.focus_handle.contains_focused(window, cx) {
            self.focus_handle.focus(window, cx);
        }
        self.text
            .update(cx, |text, cx| text.set_value("", window, cx));
        let Some(path) = self.queue.pop_front() else {
            self.added = 0;
            self.step = Step::Choose;
            cx.emit(ImportPageEvent::Finished);
            cx.notify();
            return;
        };
        let file_name: SharedString = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
            .into();
        self.step = Step::Reading {
            file_name: file_name.clone(),
        };
        let loaded = cx.background_spawn(async move {
            fs::read(&path).map(|bytes| {
                let hash = *blake3::hash(&bytes).as_bytes();
                (bytes, hash)
            })
        });
        self.task = cx.spawn_in(window, async move |this, cx| {
            let loaded = loaded.await;
            let loaded = loaded.map(|(bytes, hash)| (Format::of(&file_name, &bytes), bytes, hash));
            let updated = this.update_in(cx, |this, window, cx| match loaded {
                Ok((Err(error), _, _)) => {
                    this.problem = Some(format!("{file_name}: {}", error_message(error)).into());
                    this.next(window, cx);
                }
                Ok((Ok(format), bytes, hash)) => {
                    let imported = imported_before(this.database.read(cx).connection(), hash)
                        .unwrap_or_else(|error| {
                            eprintln!("import page: couldn't look for earlier imports: {error}");
                            None
                        });
                    let file = File {
                        file_name,
                        format,
                        bytes: Arc::new(bytes),
                        imported,
                    };
                    if this.added > 1 || file.imported.is_some() {
                        this.step = Step::Ask(file);
                        cx.notify();
                    } else {
                        this.read(file, window, cx);
                    }
                }
                Err(error) => {
                    this.problem = Some(format!("{file_name}: couldn't open it: {error}.").into());
                    this.next(window, cx);
                }
            });
            if let Err(error) = updated {
                eprintln!("import page: {error}");
            }
        });
        cx.notify();
    }

    /// Reads the file's text off the main thread, then shows it to check,
    /// or why it couldn't be read.
    fn read(&mut self, file: File, window: &mut Window, cx: &mut Context<Self>) {
        self.step = Step::Reading {
            file_name: file.file_name.clone(),
        };
        let (format, bytes) = (file.format, file.bytes.to_vec());
        let reading = cx.background_spawn(async move { import::read(format, bytes) });
        self.task = cx.spawn_in(window, async move |this, cx| {
            let reading = reading.await;
            let updated = this.update_in(cx, |this, window, cx| match reading {
                Ok(reading) => {
                    let name = name::guess(&reading);
                    // A PDF's lines end where its layout ran out of room,
                    // not where its sentences do.
                    let shown = match file.format {
                        Format::Pdf => import::rejoin(&reading.text),
                        Format::Markdown | Format::Text => reading.text,
                    };
                    // In the text, its keys work: Ctrl+Enter, Esc.
                    this.text.update(cx, |text, cx| {
                        text.set_value(shown, window, cx);
                        text.focus(window, cx);
                    });
                    this.step = Step::Confirm(Read {
                        file: Some(file),
                        name,
                        warnings: reading.warnings,
                        saving: false,
                    });
                    cx.notify();
                }
                Err(error) => {
                    this.problem =
                        Some(format!("{}: {}", file.file_name, error_message(error)).into());
                    this.next(window, cx);
                }
            });
            if let Err(error) = updated {
                eprintln!("import page: {error}");
            }
        });
        cx.notify();
    }

    /// Opens the text on the clipboard to check, or an empty page to write
    /// on when there's none.
    fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.step, Step::Choose) {
            return;
        }
        let text = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        self.write(text, window, cx);
    }

    /// Opens an empty page to write on.
    fn start_writing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.step, Step::Choose) {
            self.write(String::new(), window, cx);
        }
    }

    /// Opens text with no file to check and save, or to write when empty.
    pub(super) fn write(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.queue.clear();
        self.added = 0;
        self.problem = None;
        self.text.update(cx, |state, cx| {
            state.set_value(text, window, cx);
            state.focus(window, cx);
        });
        self.step = Step::Confirm(Read {
            file: None,
            name: None,
            warnings: Vec::new(),
            saving: false,
        });
        cx.notify();
    }

    /// Reads the file being asked about.
    fn read_asked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let step = std::mem::replace(&mut self.step, Step::Choose);
        if let Step::Ask(file) = step {
            self.problem = None;
            self.read(file, window, cx);
        } else {
            self.step = step;
        }
    }

    /// Leaves the file shown, unsaved, for the next.
    fn skip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.problem = None;
        self.next(window, cx);
    }

    /// Leaves the file shown and every one waiting, unsaved.
    fn skip_rest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.queue.clear();
        self.skip(window, cx);
    }

    pub(super) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Step::Confirm(read) = &mut self.step else {
            return;
        };
        let text = self.text.read(cx).value().to_string();
        if read.saving || text.trim().is_empty() {
            return;
        }
        read.saving = true;
        self.problem = None;
        let file = read.file.as_ref().map(|file| {
            (
                file.file_name.clone(),
                file.bytes.clone(),
                file.format.media_type(),
            )
        });
        let file_name = file.as_ref().map(|(name, _, _)| name.clone());
        let saved_text: SharedString = text.clone().into();
        // Typed text has no sizes to read before edits; it's read as saved.
        let name = match &read.file {
            Some(_) => read.name.clone(),
            None => import::read(Format::Text, text.clone().into_bytes())
                .ok()
                .and_then(|reading| name::guess(&reading)),
        };
        let saved = self.database.read(cx).write(cx, move |write| {
            let file = file.as_ref().map(|(name, bytes, media_type)| DocumentFile {
                name,
                bytes,
                media_type,
            });
            commands::import_document(write, file, &text)
        });
        self.task = cx.spawn_in(window, async move |this, cx| {
            let saved = saved.await;
            let updated = this.update_in(cx, |this, window, cx| match saved {
                Ok(document) => {
                    cx.emit(ImportPageEvent::Saved {
                        document,
                        file_name: file_name.clone(),
                        name: name.clone(),
                    });
                    // The kit's notifications live in its Root, which a
                    // test's window may not have.
                    if window.root::<Root>().flatten().is_some() {
                        window.push_notification(
                            Notification::new().message(match &file_name {
                                Some(file_name) => format!("Saved {file_name}"),
                                None => "Saved your text".to_owned(),
                            }),
                            cx,
                        );
                    }
                    let label = file_name.clone().unwrap_or_else(|| "your text".into());
                    let saved = Saved {
                        document,
                        label,
                        text: saved_text.clone(),
                        name,
                    };
                    this.set_up_ai_or_check(saved, window, cx);
                }
                Err(error) => {
                    eprintln!("import page: couldn't save the document: {error}");
                    if let Step::Confirm(read) = &mut this.step {
                        read.saving = false;
                    }
                    this.problem = Some(match &file_name {
                        Some(file_name) => {
                            format!("{file_name}: couldn't save it. Try again.").into()
                        }
                        None => "Couldn't save it. Try again.".into(),
                    });
                    cx.notify();
                }
            });
            if let Err(error) = updated {
                eprintln!("import page: {error}");
            }
        });
        cx.notify();
    }

    /// Asks for an AI provider when none is set up, so the text is checked
    /// knowing where it goes; then checks it.
    fn set_up_ai_or_check(&mut self, saved: Saved, window: &mut Window, cx: &mut Context<Self>) {
        let assigned = llm::assigned(
            self.database.read(cx).device_connection(),
            Purpose::ExtractFacts,
        );
        match assigned {
            Ok(None) => {}
            Ok(Some(_)) => return self.check(saved, window, cx),
            Err(error) => {
                eprintln!("import page: couldn't read the AI provider: {error}");
                return self.check(saved, window, cx);
            }
        }
        let setup = cx.new(|cx| AiSetup::new(self.database.clone(), window, cx));
        let subscription =
            cx.subscribe_in(&setup, window, |this, _, event, window, cx| match event {
                AiSetupEvent::Ready | AiSetupEvent::Skip => this.after_ai(window, cx),
            });
        setup.focus_handle(cx).focus(window, cx);
        self.step = Step::SetUpAi {
            setup,
            saved,
            _subscription: subscription,
        };
        cx.notify();
    }

    /// Goes on from asking for an AI provider, set up or not, to the check.
    fn after_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match std::mem::replace(&mut self.step, Step::Choose) {
            Step::SetUpAi { saved, .. } => self.check(saved, window, cx),
            step => self.step = step,
        }
    }

    /// Shows the text saved as an AI model would be sent it, hiding the
    /// user's names and the one it seemed to give.
    fn check(&mut self, saved: Saved, window: &mut Window, cx: &mut Context<Self>) {
        let Saved {
            document,
            label,
            text,
            name,
        } = saved;
        let mut names =
            redaction::names(self.database.read(cx).connection()).unwrap_or_else(|error| {
                eprintln!("import page: couldn't read the user's names: {error}");
                Vec::new()
            });
        names.extend(name);
        let stand_in =
            settings::stand_in_name(self.database.read(cx).connection()).unwrap_or_else(|error| {
                eprintln!("import page: couldn't read the stand-in name: {error}");
                Identifier::Name.placeholder().to_owned()
            });
        let check = cx.new(|cx| RedactionCheck::new(text, names, stand_in, window, cx));
        let subscription =
            cx.subscribe_in(&check, window, move |this, check, event, window, cx| {
                if let RedactionCheckEvent::Confirmed = event {
                    let (text, redaction) = {
                        let check = check.read(cx);
                        (check.text(), check.redaction())
                    };
                    this.extract(document, label.clone(), text, redaction, window, cx);
                }
                this.next(window, cx);
            });
        check.focus_handle(cx).focus(window, cx);
        self.step = Step::Check {
            check,
            _subscription: subscription,
        };
        cx.notify();
    }

    /// Sends a document saved, as `redaction` has it, for its facts, and saves
    /// what's found. It runs on while the page goes on, and a notification
    /// says how it went.
    fn extract(
        &mut self,
        document: DocumentId,
        label: SharedString,
        text: SharedString,
        redaction: Redaction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let assigned = match llm::assigned(
            self.database.read(cx).device_connection(),
            Purpose::ExtractFacts,
        ) {
            Ok(Some(assigned)) => assigned,
            Ok(None) => {
                notify(
                    set_up_ai_notice(
                        format!("To find the facts in {label}, set up an AI provider."),
                        Purpose::ExtractFacts,
                    ),
                    window,
                    cx,
                );
                return;
            }
            Err(error) => {
                eprintln!("import page: couldn't read the AI provider: {error}");
                return;
            }
        };
        notify(
            Notification::info(format!("Finding the facts in {label}…")),
            window,
            cx,
        );
        let started_at = Utc::now().timestamp_millis();
        let start = Instant::now();
        let call = llm::complete(&assigned, extraction::request(&redaction.text), cx);
        let database = self.database.clone();
        self.finding.push(document);
        cx.spawn_in(window, async move |this, cx| {
            let reply = call.await;
            let duration = start.elapsed();
            let cost = reply.as_ref().ok().and_then(|reply| reply.cost);
            let found = match &reply {
                Ok(reply) => Answer::parse(&reply.response.text())
                    .map(|answer| Extraction::locate(answer, &text, &redaction))
                    .map_err(|error| {
                        eprintln!(
                            "import page: the model's answer isn't the JSON asked for: {error}"
                        );
                        "the model's answer couldn't be read. Try again.".to_owned()
                    }),
                Err(error) => Err(error.to_string()),
            };
            let usage_limit = reply.as_ref().is_err_and(llm::Error::is_usage_limit);
            let saved = cx.update(|_, cx| {
                database.read(cx).write(cx, move |write| {
                    let reply = reply.ok();
                    llm::record(
                        write,
                        &llm::Run {
                            purpose: Purpose::ExtractFacts,
                            assigned: &assigned,
                            started_at,
                            duration,
                            calls: &[llm::Call {
                                step: llm::Step::ExtractFacts,
                                duration,
                                reply: reply.as_ref(),
                            }],
                            done: found.is_ok(),
                            document: Some(document.0),
                            job: None,
                            generation: None,
                        },
                    )?;
                    match &found {
                        Ok(extraction) => extraction::save(write, document, extraction).map(Ok),
                        Err(problem) => Ok(Err(problem.clone())),
                    }
                })
            });
            let saved = match saved {
                Ok(saved) => saved.await,
                Err(error) => {
                    eprintln!("import page: {error}");
                    return;
                }
            };
            let finished = this.update(cx, |this, cx| {
                this.finding.retain(|finding| *finding != document);
                cx.notify();
            });
            if let Err(error) = finished {
                eprintln!("import page: {error}");
            }
            let message = match saved {
                Ok(Ok(saved)) => {
                    let mut message =
                        format!("Found {} facts in {label}.", saved.added + saved.there);
                    match saved.there {
                        0 => {}
                        1 => message.push_str(" 1 was there already."),
                        count => message.push_str(&format!(" {count} were there already.")),
                    }
                    match saved.to_review {
                        0 => {}
                        1 => message.push_str(" 1 needs a look."),
                        count => message.push_str(&format!(" {count} need a look.")),
                    }
                    if let Some(cost) = cost {
                        message.push_str(&format!(" It cost {}.", llm::cost_label(cost)));
                    }
                    facts_found(message, document)
                }
                Ok(Err(problem)) => call_failed(
                    format!("Couldn't find the facts in {label}: {problem}"),
                    usage_limit,
                ),
                Err(error) => {
                    eprintln!("import page: couldn't save the facts found: {error}");
                    Notification::error(format!("Couldn't save the facts found in {label}."))
                }
            };
            if let Err(error) = cx.update(|window, cx| notify(message, window, cx)) {
                eprintln!("import page: {error}");
            }
        })
        .detach();
    }

    /// Which of the files added together is shown, when there are several.
    fn position(&self) -> Option<String> {
        (self.added > 1)
            .then(|| format!("File {} of {}", self.added - self.queue.len(), self.added))
    }

    fn render_problem(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        self.problem
            .clone()
            .map(|problem| notice(problem, cx.theme().danger))
    }

    fn render_choose(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        // The whole page takes a drop, so a file needn't land on the card.
        v_flex()
            .id("drop-target")
            .size_full()
            .overflow_y_scrollbar()
            .gap_4()
            .rounded(theme.radius_lg)
            .drag_over::<ExternalPaths>(|style, _, _, cx| {
                style.bg(cx.theme().primary.opacity(0.04))
            })
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.import(paths.paths().to_vec(), window, cx)
            }))
            .child(
                v_flex().gap_2().child(page_title("Import")).child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child("Bring your experience into Kron."),
                ),
            )
            .children(self.render_problem(cx))
            .child(
                v_flex()
                    .id("drop-card")
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .py_8()
                    .px_5()
                    .bg(theme.popover)
                    .rounded(theme.radius_lg)
                    .border_1()
                    .border_dashed()
                    .border_color(theme.border)
                    .drag_over::<ExternalPaths>(|style, _, _, cx| {
                        style.border_color(cx.theme().primary)
                    })
                    .child(
                        Icon::new(IconName::Inbox)
                            .size(px(28.))
                            .text_color(theme.muted_foreground),
                    )
                    .child(
                        v_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("Drop your CV here"),
                            )
                            .child(caption("PDF, Markdown or plain text.", cx)),
                    )
                    .child(
                        Button::new("browse")
                            .label("Choose files…")
                            .primary()
                            .with_size(CONTROL)
                            .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx))),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_3()
                    .p_5()
                    .rounded(theme.radius_lg)
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.popover)
                    .child(
                        Icon::new(IconName::Copy)
                            .size(px(20.))
                            .text_color(theme.muted_foreground),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_0p5()
                            .child(div().child("Start with text"))
                            .child(caption(
                                "Text from a website, a document or your LinkedIn page.",
                                cx,
                            )),
                    )
                    .child(
                        Button::new("write")
                            .label("Write")
                            .ghost()
                            .with_size(CONTROL)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.start_writing(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("paste")
                            .label("Paste")
                            .with_size(CONTROL)
                            .on_click(cx.listener(|this, _, window, cx| this.paste(window, cx))),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .px_1()
                    .pt_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child("You're in control of what is shared"),
                    )
                    .child(caption(
                        "Files are read on this device. Review the text, then choose which \
                         personal details to hide before an AI model receives it.",
                        cx,
                    )),
            )
    }

    fn render_ask(&self, file: &File, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let earlier = file.imported.as_ref().map(|imported| {
            let date = imported.added_at.with_timezone(&Local).format("%b %-d, %Y");
            if imported.file_name == file.file_name.as_ref() {
                format!("You already imported this file on {date}.")
            } else {
                format!(
                    "You already imported this file on {date}, as {}.",
                    imported.file_name
                )
            }
        });
        v_flex()
            .gap_3()
            .children(self.position().map(|position| caption(position, cx)))
            .child(page_title(format!("Import {}?", file.file_name)))
            .children(self.render_problem(cx))
            .when(self.added > 1, |this| {
                this.child(caption(
                    "Several files were added at once, so each is checked before it's read, in \
                     case one was added by mistake.",
                    cx,
                ))
            })
            .children(earlier.map(|earlier| notice(earlier, theme.warning)))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("read")
                            .label("Read it")
                            .primary()
                            .with_size(CONTROL)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.read_asked(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("skip")
                            .label("Skip")
                            .ghost()
                            .with_size(CONTROL)
                            .on_click(cx.listener(|this, _, window, cx| this.skip(window, cx))),
                    )
                    .when(!self.queue.is_empty(), |this| {
                        this.child(
                            Button::new("skip-rest")
                                .label("Skip the rest")
                                .ghost()
                                .with_size(CONTROL)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.skip_rest(window, cx)),
                                ),
                        )
                    }),
            )
    }

    fn render_confirm(&self, read: &Read, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let empty = self.text.read(cx).value().trim().is_empty();
        // Among several files, the next is already chosen.
        let other = if self.added > 1 {
            Some(
                Button::new("skip")
                    .label("Skip")
                    .on_click(cx.listener(|this, _, window, cx| this.skip(window, cx))),
            )
        } else {
            read.file.as_ref().map(|_| {
                Button::new("choose-another")
                    .label("Choose another file")
                    .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx)))
            })
        };
        let (heading, description) = match &read.file {
            Some(file) => (
                "Check the text",
                format!(
                    "The text read from {}. Correct anything that's wrong: facts are taken from \
                     this text. Nothing has been sent anywhere.",
                    file.file_name
                ),
            ),
            None => (
                "Your text",
                "Paste or write your CV, or anything else about your work: facts are taken \
                 from this text. Nothing has been sent anywhere."
                    .to_owned(),
            ),
        };
        v_flex()
            .size_full()
            .gap_3()
            .children(self.position().map(|position| caption(position, cx)))
            .child(
                h_flex()
                    .flex_wrap()
                    .justify_between()
                    .gap_3()
                    .child(page_title(heading))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("cancel")
                                    .label("Cancel")
                                    .ghost()
                                    .with_size(CONTROL)
                                    .disabled(read.saving)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.skip_rest(window, cx)
                                    })),
                            )
                            .children(other.map(|other| {
                                other.ghost().with_size(CONTROL).disabled(read.saving)
                            }))
                            .child(
                                Button::new("save")
                                    .label("Save")
                                    .primary()
                                    .with_size(CONTROL)
                                    .disabled(read.saving || empty)
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.save(window, cx)),
                                    ),
                            ),
                    ),
            )
            .child(caption(description, cx))
            .children(self.render_problem(cx))
            .children(
                read.warnings
                    .iter()
                    .map(|warning| notice(warning_message(warning), theme.warning)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(text_field(Textarea::new(&self.text).h_full(), &self.text, cx).h_full()),
            )
    }
}

enum Step {
    Choose,
    /// Loading a file, or reading its text.
    Reading {
        file_name: SharedString,
    },
    /// Asking whether to read a file: one of several added together, or one
    /// imported before.
    Ask(File),
    Confirm(Read),
    /// Asking for an AI provider, with none set up, before the check.
    SetUpAi {
        setup: Entity<AiSetup>,
        saved: Saved,
        _subscription: Subscription,
    },
    /// Showing the text saved as an AI model would be sent it.
    Check {
        check: Entity<RedactionCheck>,
        _subscription: Subscription,
    },
}

/// The notification saying a document's facts were found. Its button keeps it
/// up until closed, so it's tagged for the workspace to close once the user
/// has moved on to a résumé.
pub(super) struct FactsFound;

pub(super) fn facts_found(message: String, document: DocumentId) -> Notification {
    Notification::success(message)
        .id1::<FactsFound>(document.0.to_string())
        .action(|_, _, cx| {
            Button::new("show-facts")
                .label("Show facts")
                .with_size(CONTROL)
                .on_click(cx.listener(|notification, _, window, cx| {
                    notification.dismiss(window, cx);
                    window.dispatch_action(Box::new(ShowFacts), cx);
                }))
        })
}

/// A document just saved, on its way to being checked.
struct Saved {
    document: DocumentId,
    /// Its file's name, or "your text".
    label: SharedString,
    text: SharedString,
    /// The name it seemed to give, hidden in the check.
    name: Option<String>,
}

/// A file loaded, not read yet.
struct File {
    file_name: SharedString,
    format: Format,
    bytes: Arc<Vec<u8>>,
    /// The last import of the same file, if it was imported before.
    imported: Option<Imported>,
}

struct Imported {
    file_name: String,
    added_at: DateTime<Utc>,
}

/// Text waiting for the user to check and save it.
struct Read {
    /// The file it was read from; none when pasted or written.
    file: Option<File>,
    /// The name the file seemed to give, read before the user's edits.
    name: Option<String>,
    warnings: Vec<Warning>,
    saving: bool,
}

/// The latest import of the file with this hash that's still there.
fn imported_before(connection: &Connection, hash: [u8; 32]) -> Result<Option<Imported>, Error> {
    Ok(connection
        .query_row(
            "SELECT file_name, added_at FROM documents
             WHERE file_hash = ?1 AND deleted_at IS NULL
             ORDER BY added_at DESC LIMIT 1",
            [hash],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()?
        .map(|(file_name, added_at)| Imported {
            file_name,
            added_at: DateTime::from_timestamp_millis(added_at).unwrap_or_default(),
        }))
}

/// Why a file couldn't be read, in words for the user.
fn error_message(error: import::Error) -> &'static str {
    match error {
        import::Error::Encrypted => {
            "this PDF is locked with a password. Save a copy without one and import that."
        }
        import::Error::Invalid => "it's damaged, or isn't the kind of file its name says.",
        import::Error::NoText => {
            "this PDF has no text in it, only pictures of text, like a scan. Export your CV \
             again from where you wrote it, as a PDF."
        }
        import::Error::Empty => "there's no text in it.",
        import::Error::Encoding => {
            "its text isn't in a known encoding. Save it as UTF-8 and import it again."
        }
        import::Error::Unsupported => {
            "this kind of file can't be imported yet. Import a PDF, Markdown or text file."
        }
    }
}

fn warning_message(warning: &Warning) -> String {
    match warning {
        Warning::NoText { page } => format!(
            "Page {} is only pictures, like a scan, so none of its text is below. Type in \
             what it says.",
            page + 1
        ),
        Warning::DrawnFont { page } => format!(
            "Page {} uses a font that doesn't say what some of its letters are, so some words \
             below have letters missing. Fix them before saving.",
            page + 1
        ),
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{ClipboardItem, TestAppContext, VisualTestContext};

    use super::*;
    use crate::database::TemporaryDirectory;
    use crate::workspace::testing;

    const LATEX: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/import/pdf/latex.pdf");
    const SIDEBAR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/import/pdf/sidebar.pdf");
    const MARKDOWN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/import/markdown/cv.md");
    const UNSUPPORTED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");

    struct Open<'a> {
        page: Entity<ImportPage>,
        database: Entity<Database>,
        cx: &'a mut VisualTestContext,
        _directory: TemporaryDirectory,
    }

    /// Where the page is, as a test checks it.
    #[derive(Debug, PartialEq)]
    enum Shown {
        Choose,
        Reading,
        /// The file asked about, and whether it was imported before.
        Ask(String, bool),
        Confirm(String),
        /// Text pasted or written, with no file.
        Typed,
        /// Asking for an AI provider, before the check.
        SetUpAi,
        /// The text saved, as an AI model would be sent it.
        Check(String),
    }

    fn open(app: &mut TestAppContext) -> Open<'_> {
        open_on(app, testing::open_sample)
    }

    fn open_on(
        app: &mut TestAppContext,
        data: fn(&mut TestAppContext) -> (Entity<Database>, TemporaryDirectory),
    ) -> Open<'_> {
        let (database, directory) = data(app);
        let (page, cx) =
            app.add_window_view(|window, cx| ImportPage::new(database.clone(), window, cx));
        Open {
            page,
            database,
            cx,
            _directory: directory,
        }
    }

    impl Open<'_> {
        fn import(&mut self, paths: &[&str]) {
            let paths = paths.iter().map(PathBuf::from).collect();
            self.page
                .update_in(self.cx, |page, window, cx| page.import(paths, window, cx));
            self.cx.run_until_parked();
        }

        fn act(
            &mut self,
            action: impl FnOnce(&mut ImportPage, &mut Window, &mut Context<ImportPage>),
        ) {
            self.page.update_in(self.cx, action);
            self.cx.run_until_parked();
        }

        fn shown(&mut self) -> Shown {
            self.page.read_with(self.cx, |page, cx| match &page.step {
                Step::Choose => Shown::Choose,
                Step::Reading { .. } => Shown::Reading,
                Step::Ask(file) => Shown::Ask(file.file_name.to_string(), file.imported.is_some()),
                Step::Confirm(read) => match &read.file {
                    Some(file) => Shown::Confirm(file.file_name.to_string()),
                    None => Shown::Typed,
                },
                Step::SetUpAi { .. } => Shown::SetUpAi,
                Step::Check { check, .. } => Shown::Check(check.read(cx).redaction().text),
            })
        }

        fn text(&mut self) -> String {
            self.page
                .read_with(self.cx, |page, cx| page.text.read(cx).value().to_string())
        }

        fn set_text(&mut self, value: &str) {
            let text = self.page.read_with(self.cx, |page, _| page.text.clone());
            text.update_in(self.cx, |text, window, cx| {
                text.set_value(value.to_owned(), window, cx)
            });
        }

        /// Saves the text, and goes on without AI when asked for it, as
        /// these databases have none set up.
        fn save(&mut self) {
            self.page
                .update_in(self.cx, |page, window, cx| page.save(window, cx));
            testing::settle(self.cx, &self.database);
            self.page
                .update_in(self.cx, |page, window, cx| page.after_ai(window, cx));
            self.cx.run_until_parked();
        }

        fn problem(&mut self) -> String {
            self.page
                .read_with(self.cx, |page, _| page.problem.clone().unwrap_or_default())
                .to_string()
        }

        /// The saved texts of documents with no file, pasted or written, as
        /// the sample's notes are, oldest first.
        fn saved_without_file(&mut self) -> Vec<String> {
            let saved = self.database.read_with(self.cx, |database, _| {
                database
                    .connection()
                    .prepare(
                        "SELECT document_texts.text
                         FROM documents
                         JOIN document_texts ON document_texts.document_id = documents.id
                         WHERE documents.file_hash IS NULL
                         ORDER BY documents.id",
                    )
                    .and_then(|mut statement| {
                        statement
                            .query_map([], |row| row.get(0))?
                            .collect::<Result<Vec<_>, _>>()
                    })
            });
            match saved {
                Ok(saved) => saved,
                Err(error) => panic!("couldn't read the documents: {error}"),
            }
        }

        /// The saved texts of documents imported from `file_name`.
        fn saved(&mut self, file_name: &str) -> Vec<(String, String)> {
            let saved = self.database.read_with(self.cx, |database, _| {
                database
                    .connection()
                    .prepare(
                        "SELECT document_texts.text, files.media_type
                         FROM documents
                         JOIN document_texts ON document_texts.document_id = documents.id
                         JOIN files ON files.hash = documents.file_hash
                         WHERE documents.file_name = ?1",
                    )
                    .and_then(|mut statement| {
                        statement
                            .query_map([file_name], |row| Ok((row.get(0)?, row.get(1)?)))?
                            .collect::<Result<Vec<_>, _>>()
                    })
            });
            match saved {
                Ok(saved) => saved,
                Err(error) => panic!("couldn't read the documents: {error}"),
            }
        }
    }

    #[test]
    fn a_pdf_is_read_and_saved_with_the_text_as_corrected() {
        let mut app = TestAppContext::single();
        let mut open = open(&mut app);
        open.import(&[LATEX]);
        assert_eq!(
            open.shown(),
            Shown::Confirm("latex.pdf".into()),
            "one new file isn't asked about"
        );
        assert!(open.text().starts_with("Alex Rahman\n"));
        assert!(
            open.text()
                .contains("without a single customer-facing outage during the move."),
            "a sentence the layout broke is on one line"
        );
        open.set_text("Alex Rahman\nBackend engineer");
        open.save();
        assert_eq!(
            open.saved("latex.pdf"),
            [(
                "Alex Rahman\nBackend engineer".to_owned(),
                Format::Pdf.media_type().to_owned()
            )]
        );
        assert_eq!(
            open.shown(),
            Shown::Check("Jordan Ellis\nBackend engineer".into()),
            "then it's shown as it would be sent"
        );
        open.cx.simulate_keystrokes("ctrl-enter");
        assert_eq!(open.shown(), Shown::Choose, "it's ready for the next file");
    }

    #[test]
    fn markdown_is_saved_as_the_text_it_shows() {
        let mut app = TestAppContext::single();
        let mut open = open(&mut app);
        open.import(&[MARKDOWN]);
        assert_eq!(open.shown(), Shown::Confirm("cv.md".into()));
        assert!(
            open.text()
                .starts_with("Alex Rahman\n\nalex.rahman@example.com · GitHub\n")
        );
        open.save();
        let saved = open.saved("cv.md");
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].1, "text/markdown");
    }

    #[test]
    fn pasted_text_is_checked_and_saved_with_no_file() {
        let mut app = TestAppContext::single();
        let mut open = open(&mut app);
        open.cx
            .write_to_clipboard(ClipboardItem::new_string("Alex Rahman\nRust".into()));
        open.import(&[LATEX]);
        open.act(|page, window, cx| page.paste(window, cx));
        assert_eq!(
            open.shown(),
            Shown::Confirm("latex.pdf".into()),
            "pasting into the text of a file isn't replacing it"
        );
        open.act(|page, window, cx| page.skip_rest(window, cx));
        open.act(|page, window, cx| page.focus_handle.focus(window, cx));
        open.cx.simulate_keystrokes("ctrl-v");
        assert_eq!(open.shown(), Shown::Typed, "Ctrl+V on the page pastes");
        assert_eq!(open.text(), "Alex Rahman\nRust");
        let before = open.saved_without_file().len();
        open.save();
        assert_eq!(
            open.shown(),
            Shown::Check("Jordan Ellis\nRust".into()),
            "the name typed is hidden too"
        );
        open.cx.simulate_keystrokes("escape");
        assert_eq!(open.shown(), Shown::Choose);
        let saved = open.saved_without_file();
        assert_eq!(saved.len(), before + 1);
        assert_eq!(saved.last().map(String::as_str), Some("Alex Rahman\nRust"));
    }

    /// Saves an OpenAI provider, as Settings would, with no key.
    fn add_provider(write: &mut crate::database::Write) -> Result<(), Error> {
        llm::add_provider(write, "OpenAI", "openai", None, "gpt-5.4-mini").map(drop)
    }

    #[test]
    fn with_no_ai_set_up_it_asks_for_one_before_the_check() {
        let mut app = TestAppContext::single();
        let mut open = open(&mut app);
        open.act(|page, window, cx| page.write("Rust".to_owned(), window, cx));
        open.act(|page, window, cx| page.save(window, cx));
        testing::settle(open.cx, &open.database);
        assert_eq!(open.shown(), Shown::SetUpAi);
        open.cx.update(|window, cx| {
            use gpui_kit::test::TestWindowExt;
            window.render_frame(cx);
            let chatgpt = window.find("continue-with-chatgpt").bounds();
            let key = window.find("save-key").bounds();
            assert!(
                chatgpt.top() < key.top(),
                "the ChatGPT plan is offered first"
            );
        });
        // As in Settings, which "Use another provider" opens.
        testing::run(open.cx, &open.database, add_provider);
        assert_eq!(
            open.shown(),
            Shown::Check("Rust".into()),
            "set up elsewhere, it goes on"
        );
    }

    #[test]
    fn with_ai_set_up_the_check_comes_straight_after_saving() {
        let mut app = TestAppContext::single();
        let mut open = open(&mut app);
        testing::run(open.cx, &open.database, add_provider);
        open.act(|page, window, cx| page.write("Rust".to_owned(), window, cx));
        open.act(|page, window, cx| page.save(window, cx));
        testing::settle(open.cx, &open.database);
        assert_eq!(open.shown(), Shown::Check("Rust".into()));
    }

    #[test]
    fn a_document_saved_before_is_checked_before_its_facts_are_found() {
        let mut app = TestAppContext::single();
        let mut open = open_on(&mut app, testing::open_empty);
        testing::run(open.cx, &open.database, |write| {
            let document = commands::import_document(write, None, "Sami ul Haque\nRust\n")?;
            commands::add_name(write, "Sami ul Haque", Some(document)).map(|_| ())
        });
        let document = open.database.read_with(open.cx, |database, _| {
            database
                .connection()
                .query_row("SELECT id FROM documents", [], |row| row.get(0))
                .map(DocumentId)
        });
        let Ok(document) = document else {
            panic!("the document saved: {document:?}");
        };
        open.act(|page, window, cx| page.find_facts(document, window, cx));
        assert_eq!(open.shown(), Shown::Check("Jordan Ellis\nRust\n".into()));
    }

    #[test]
    fn the_name_read_is_hidden_before_the_user_confirms_it() {
        let mut app = TestAppContext::single();
        // On first launch, with no Name fact yet.
        let mut open = open_on(&mut app, testing::open_empty);
        open.act(|page, window, cx| {
            page.write("Sami ul Haque\nsami@example.com\n".into(), window, cx)
        });
        open.save();
        assert_eq!(
            open.shown(),
            Shown::Check("Jordan Ellis\n[EMAIL_1]\n".into())
        );
    }

    #[test]
    fn written_text_starts_empty() {
        let mut app = TestAppContext::single();
        let mut open = open(&mut app);
        open.import(&[LATEX]);
        open.act(|page, window, cx| page.focus_handle.focus(window, cx));
        open.cx.simulate_keystrokes("ctrl-n");
        assert_eq!(
            open.shown(),
            Shown::Confirm("latex.pdf".into()),
            "a file's text isn't left for an empty page"
        );
        open.act(|page, window, cx| page.skip_rest(window, cx));
        open.act(|page, window, cx| page.focus_handle.focus(window, cx));
        open.cx.simulate_keystrokes("ctrl-n");
        assert_eq!(open.shown(), Shown::Typed, "Ctrl+N on the page opens it");
        open.cx.simulate_keystrokes("x escape");
        assert_eq!(
            open.shown(),
            Shown::Choose,
            "Esc in the text field leaves it"
        );
        open.cx.simulate_keystrokes("ctrl-n");
        assert_eq!(open.text(), "");
        open.set_text("Organized Code Fest 2019.");
        let before = open.saved_without_file().len();
        open.cx.simulate_keystrokes("ctrl-enter");
        testing::settle(open.cx, &open.database);
        let saved = open.saved_without_file();
        assert_eq!(saved.len(), before + 1);
        assert_eq!(
            saved.last().map(String::as_str),
            Some("Organized Code Fest 2019.")
        );
        assert_eq!(open.shown(), Shown::SetUpAi, "with no AI set up");
        // Esc goes on without it, and Ctrl+Enter confirms the check.
        open.cx.simulate_keystrokes("escape ctrl-enter");
        assert_eq!(open.shown(), Shown::Choose);
        open.cx.simulate_keystrokes("ctrl-n");
        assert_eq!(
            open.shown(),
            Shown::Typed,
            "keys still work once the text field and the check are gone"
        );
    }

    #[test]
    fn a_files_text_takes_the_keys() {
        let mut app = TestAppContext::single();
        let mut open = open(&mut app);
        open.import(&[LATEX]);
        open.cx.simulate_keystrokes("ctrl-enter");
        testing::settle(open.cx, &open.database);
        assert_eq!(open.saved("latex.pdf").len(), 1);
    }

    #[test]
    fn empty_text_is_not_saved() {
        let mut app = TestAppContext::single();
        let mut open = open(&mut app);
        open.import(&[LATEX]);
        open.set_text("  \n");
        open.save();
        assert_eq!(open.saved("latex.pdf"), []);
    }

    #[test]
    fn a_file_read_can_be_left_without_saving() {
        let mut app = TestAppContext::single();
        let mut open = open(&mut app);
        open.import(&[LATEX]);
        open.act(|page, window, cx| page.skip_rest(window, cx));
        assert_eq!(open.shown(), Shown::Choose);
        assert_eq!(open.text(), "", "its text doesn't linger");

        open.import(&[LATEX, SIDEBAR]);
        open.act(|page, window, cx| page.read_asked(window, cx));
        assert_eq!(open.shown(), Shown::Confirm("latex.pdf".into()));
        open.act(|page, window, cx| page.skip_rest(window, cx));
        assert_eq!(
            open.shown(),
            Shown::Choose,
            "the files waiting are left too"
        );
        assert_eq!(open.text(), "");
        assert_eq!(open.saved("latex.pdf"), []);
        assert_eq!(open.saved("sidebar.pdf"), []);
    }

    #[test]
    fn a_file_that_cant_be_read_says_why() {
        let mut app = TestAppContext::single();
        let mut open = open(&mut app);
        open.import(&[UNSUPPORTED]);
        assert_eq!(open.shown(), Shown::Choose);
        let problem = open.problem();
        assert!(
            problem.starts_with("Cargo.toml: this kind of file can't be imported"),
            "{problem}"
        );
        open.import(&[concat!(env!("CARGO_MANIFEST_DIR"), "/no such file.pdf")]);
        let problem = open.problem();
        assert!(
            problem.starts_with("no such file.pdf: couldn't open it"),
            "{problem}"
        );
    }

    #[test]
    fn a_file_imported_before_is_asked_about_first() {
        let mut app = TestAppContext::single();
        let mut open = open(&mut app);
        open.import(&[LATEX]);
        open.save();
        open.import(&[LATEX]);
        assert_eq!(open.shown(), Shown::Ask("latex.pdf".into(), true));
        open.act(|page, window, cx| page.skip(window, cx));
        assert_eq!(open.shown(), Shown::Choose);
        assert_eq!(open.saved("latex.pdf").len(), 1);

        open.import(&[LATEX]);
        open.act(|page, window, cx| page.read_asked(window, cx));
        assert_eq!(open.shown(), Shown::Confirm("latex.pdf".into()));
        open.save();
        assert_eq!(
            open.saved("latex.pdf").len(),
            2,
            "importing it again is the user's call"
        );
    }

    #[test]
    fn files_added_together_are_asked_about_one_at_a_time() {
        let mut app = TestAppContext::single();
        let mut open = open(&mut app);
        open.import(&[LATEX, UNSUPPORTED, SIDEBAR, LATEX]);
        assert_eq!(open.shown(), Shown::Ask("latex.pdf".into(), false));
        open.act(|page, window, cx| page.skip(window, cx));
        assert_eq!(
            open.shown(),
            Shown::Ask("sidebar.pdf".into(), false),
            "a kind of file that can't be read isn't asked about"
        );
        let problem = open.problem();
        assert!(
            problem.starts_with("Cargo.toml: this kind of file can't be imported"),
            "{problem}"
        );
        open.act(|page, window, cx| page.read_asked(window, cx));
        assert_eq!(open.shown(), Shown::Confirm("sidebar.pdf".into()));
        open.save();
        assert!(matches!(open.shown(), Shown::Check(_)));
        open.cx.simulate_keystrokes("escape");
        assert_eq!(
            open.shown(),
            Shown::Ask("latex.pdf".into(), false),
            "Esc leaves the check, not the files waiting: the text is saved"
        );
        open.act(|page, window, cx| page.skip_rest(window, cx));
        assert_eq!(open.shown(), Shown::Choose);
        assert_eq!(open.saved("sidebar.pdf").len(), 1);
        assert_eq!(open.saved("latex.pdf"), [], "skipped files aren't saved");
    }
}
