// The form a job is added with: the description pasted from the posting
// first, then its title and company, filled in from the description for the
// user to confirm, and its link. Fetching the description from the link
// comes later, so the link is kept.

use super::parts::CONTROL;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{ActiveTheme, Disableable, Sizable, h_flex, v_flex};
use gpui_kit::{
    App, AppContext, Context, Entity, EventEmitter, IntoElement, SharedString, Subscription, Task,
    Window, div, prelude::*,
};

use super::parts::{caption, text_field};
use crate::database::Database;
use crate::model::JobId;
use crate::model::commands::{self, NewJob};
use crate::model::job_ad::JobAd;

/// The longest each field may be, in characters, as the database keeps them.
const TITLE_LENGTH: usize = 256;
const COMPANY_LENGTH: usize = 256;
const LINK_LENGTH: usize = 2048;
const DESCRIPTION_LENGTH: usize = 20_480;

pub enum JobFormEvent {
    Added(JobId),
    Cancelled,
}

pub struct JobForm {
    database: Entity<Database>,
    title: Entity<InputState>,
    company: Entity<InputState>,
    link: Entity<InputState>,
    description: Entity<TextareaState>,
    /// What the description gave the title and company, last it was read.
    /// A field still holding it follows the description.
    read: JobAd,
    /// The user typed in the title or the company, clearing it included:
    /// it's theirs, and the description no longer fills it.
    title_typed: bool,
    company_typed: bool,
    /// Why the job couldn't be added.
    problem: Option<SharedString>,
    /// Why it can't be added yet, said beside the button.
    waiting: Option<SharedString>,
    /// Said above the fields.
    intro: &'static str,
    add_label: &'static str,
    cancel_label: &'static str,
    task: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<JobFormEvent> for JobForm {}

impl Render for JobForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let filled = |input: &Entity<InputState>| !input.read(cx).value().trim().is_empty();
        let ready = filled(&self.title)
            && filled(&self.company)
            && !self.description.read(cx).value().trim().is_empty()
            && self.waiting.is_none();
        let label = |text: &'static str| {
            div()
                .text_sm()
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .child(text)
        };
        v_flex()
            .gap_4()
            .child(caption(self.intro, cx))
            .child(
                v_flex()
                    .gap_1()
                    .child(label("Job description"))
                    .child(text_field(
                        Textarea::new(&self.description),
                        &self.description,
                        cx,
                    )),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_3()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap_1()
                                    .min_w_0()
                                    .child(label("Role"))
                                    .child(text_field(Input::new(&self.title), &self.title, cx)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .child(label("Company"))
                                    .child(text_field(
                                        Input::new(&self.company),
                                        &self.company,
                                        cx,
                                    )),
                            ),
                    )
                    .when(self.shows_read(cx), |this| {
                        this.child(caption(
                            "Filled in from the description. Check they're right.",
                            cx,
                        ))
                    }),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(label("Posting link (optional)"))
                    .child(text_field(Input::new(&self.link), &self.link, cx)),
            )
            .children(
                self.problem
                    .clone()
                    .map(|problem| div().text_sm().text_color(theme.danger).child(problem)),
            )
            .child(
                h_flex()
                    .pt_3()
                    .border_t_1()
                    .border_color(theme.border)
                    .justify_end()
                    .items_center()
                    .gap_2()
                    .when_some(self.waiting.clone(), |this, waiting| {
                        this.child(div().flex_1().min_w_0().child(caption(waiting, cx)))
                    })
                    .child(
                        Button::new("cancel-job")
                            .label(self.cancel_label)
                            .ghost()
                            .with_size(CONTROL)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(JobFormEvent::Cancelled))),
                    )
                    .child(
                        Button::new("add-job")
                            .label(self.add_label)
                            .primary()
                            .with_size(CONTROL)
                            .disabled(!ready)
                            .on_click(cx.listener(|this, _, _, cx| this.add(cx))),
                    ),
            )
    }
}

impl JobForm {
    pub fn new(database: Entity<Database>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = |placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let title = input("e.g. Senior Backend Engineer", window, cx);
        let company = input("e.g. Cinder Labs", window, cx);
        let link = input("e.g. https://cinderlabs.com/careers/backend", window, cx);
        let description = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(8, 16)
                .placeholder("Paste the job's description from its posting.")
        });
        // Typing in any field changes whether the job can be added.
        let mut subscriptions: Vec<Subscription> = [&title, &company, &link]
            .into_iter()
            .map(|field| cx.observe(field, |_, _, cx| cx.notify()))
            .collect();
        // Only the user's typing says so: filling a field in from the
        // description sends no event.
        subscriptions.push(cx.subscribe(&title, |this, _, event: &InputEvent, _| {
            if let InputEvent::Change = event {
                this.title_typed = true;
            }
        }));
        subscriptions.push(cx.subscribe(&company, |this, _, event: &InputEvent, _| {
            if let InputEvent::Change = event {
                this.company_typed = true;
            }
        }));
        subscriptions.push(cx.subscribe_in(
            &description,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::Change = event {
                    this.read_description(window, cx);
                    cx.notify();
                }
            },
        ));
        Self {
            database,
            title,
            company,
            link,
            description,
            read: JobAd::default(),
            title_typed: false,
            company_typed: false,
            problem: None,
            waiting: None,
            intro: "Paste the posting of a role you're interested in.",
            add_label: "Add job",
            cancel_label: "Cancel",
            task: Task::ready(()),
            _subscriptions: subscriptions,
        }
    }

    /// What it says above the fields and on its buttons, for a form used
    /// other than to add a job.
    pub fn labels(mut self, intro: &'static str, add: &'static str, cancel: &'static str) -> Self {
        self.intro = intro;
        self.add_label = add;
        self.cancel_label = cancel;
        self
    }

    /// Holds the job back from being added, saying why, until it's `None`.
    pub fn set_waiting(&mut self, waiting: Option<SharedString>, cx: &mut Context<Self>) {
        if self.waiting != waiting {
            self.waiting = waiting;
            cx.notify();
        }
    }

    /// Puts the cursor in the description, where a job starts. Once the
    /// dialog it's in has opened: the dialog takes focus as it opens.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.description
            .update(cx, |description, cx| description.focus(window, cx));
    }

    /// Fills the title and company from the description, where they're
    /// empty or still hold what it gave them before.
    fn read_description(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let read = JobAd::read(&self.description.read(cx).value());
        for (field, typed, before, now) in [
            (&self.title, self.title_typed, &self.read.role, &read.role),
            (
                &self.company,
                self.company_typed,
                &self.read.company,
                &read.company,
            ),
        ] {
            let value = field.read(cx).value().trim().to_owned();
            let follows = value.is_empty() || before.as_deref() == Some(value.as_str());
            let now = now.as_deref().unwrap_or_default();
            if !typed && follows && value != now {
                field.update(cx, |field, cx| field.set_value(now.to_owned(), window, cx));
            }
        }
        self.read = read;
    }

    /// Whether the title or company still holds what the description gave
    /// it, for the user to check.
    fn shows_read(&self, cx: &App) -> bool {
        [
            (&self.title, self.title_typed, &self.read.role),
            (&self.company, self.company_typed, &self.read.company),
        ]
        .into_iter()
        .any(|(field, typed, read)| {
            !typed
                && read
                    .as_deref()
                    .is_some_and(|read| field.read(cx).value().trim() == read)
        })
    }

    /// Fills the fields, as the user would.
    #[cfg(test)]
    pub fn fill(
        &self,
        title: &str,
        company: &str,
        description: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        for (input, value) in [(&self.title, title), (&self.company, company)] {
            input.update(cx, |input, cx| {
                input.set_value(value.to_owned(), window, cx)
            });
        }
        self.description.update(cx, |input, cx| {
            input.set_value(description.to_owned(), window, cx)
        });
    }

    /// Puts the cursor in the company, a one-line field, where Enter isn't
    /// a line break.
    #[cfg(test)]
    pub fn focus_company(&self, window: &mut Window, cx: &mut App) {
        self.company
            .update(cx, |company, cx| company.focus(window, cx));
    }

    pub(super) fn add(&mut self, cx: &mut Context<Self>) {
        let value = |input: &Entity<InputState>| input.read(cx).value().trim().to_owned();
        let title = value(&self.title);
        let company = value(&self.company);
        let link = value(&self.link);
        let description = self.description.read(cx).value().trim().to_owned();
        if title.is_empty()
            || company.is_empty()
            || description.is_empty()
            || self.waiting.is_some()
        {
            return;
        }
        let too_long = [
            ("title", &title, TITLE_LENGTH),
            ("company", &company, COMPANY_LENGTH),
            ("link", &link, LINK_LENGTH),
            ("description", &description, DESCRIPTION_LENGTH),
        ]
        .into_iter()
        .find(|(_, text, length)| text.chars().count() > *length);
        if let Some((field, _, length)) = too_long {
            self.problem =
                Some(format!("The {field} is longer than Kron keeps, {length} characters.").into());
            cx.notify();
            return;
        }
        let added = self.database.read(cx).write(cx, move |write| {
            commands::add_job(
                write,
                &NewJob {
                    title: &title,
                    company: &company,
                    url: Some(link.as_str()).filter(|link| !link.is_empty()),
                    description: &description,
                },
            )
        });
        self.task = cx.spawn(async move |this, cx| {
            let result = added.await;
            if let Err(error) = this.update(cx, |this, cx| match result {
                Ok(job) => cx.emit(JobFormEvent::Added(job)),
                Err(error) => {
                    eprintln!("job form: couldn't add the job: {error}");
                    this.problem = Some(format!("Couldn't add the job: {error}.").into());
                    cx.notify();
                }
            }) {
                eprintln!("job form: {error}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::TestAppContext;

    use super::*;
    use crate::workspace::testing;

    #[test]
    fn a_job_added_is_saved_wishlisted_with_its_description() {
        let mut app = TestAppContext::single();
        let (database, _directory) = testing::open_empty(&mut app);
        let (form, cx) = app.add_window_view({
            let database = database.clone();
            |window, cx| JobForm::new(database, window, cx)
        });
        let added = Rc::new(Cell::new(None));
        cx.update(|_, cx| {
            let added = added.clone();
            cx.subscribe(&form, move |_, event: &JobFormEvent, _| {
                if let JobFormEvent::Added(job) = event {
                    added.set(Some(*job));
                }
            })
            .detach();
        });
        let fill = |cx: &mut gpui_kit::VisualTestContext, title: &str, description: &str| {
            let (title_input, company, description_input) = form.read_with(cx, |form, _| {
                (
                    form.title.clone(),
                    form.company.clone(),
                    form.description.clone(),
                )
            });
            title_input.update_in(cx, |input, window, cx| input.set_value(title, window, cx));
            company.update_in(cx, |input, window, cx| {
                input.set_value(" Cinder Labs ", window, cx)
            });
            description_input.update_in(cx, |input, window, cx| {
                input.set_value(description, window, cx)
            });
        };

        fill(cx, "Senior Rust Engineer", "  ");
        form.update(cx, |form, cx| form.add(cx));
        testing::settle(cx, &database);
        assert_eq!(added.get(), None, "not without a description");

        fill(
            cx,
            "Senior Rust Engineer",
            "Build the ingest pipeline in Rust.\n",
        );
        form.update(cx, |form, cx| form.add(cx));
        testing::settle(cx, &database);
        let Some(job) = added.get() else {
            panic!("the job wasn't added");
        };
        let saved = database.read_with(cx, |database, _| {
            database.connection().query_row(
                "SELECT jobs.title, jobs.company, jobs.url, job_descriptions.text, events.kind
                 FROM jobs
                 JOIN job_descriptions ON job_descriptions.job_id = jobs.id
                 JOIN events ON events.job_id = jobs.id
                 WHERE jobs.id = ?1",
                [job.0],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                    ))
                },
            )
        });
        assert_eq!(
            saved.ok(),
            Some((
                "Senior Rust Engineer".to_owned(),
                "Cinder Labs".to_owned(),
                None,
                "Build the ingest pipeline in Rust.".to_owned(),
                "wishlisted".to_owned(),
            ))
        );
    }

    #[test]
    fn a_pasted_description_fills_the_role_and_company_the_user_hasnt_typed() {
        let mut app = TestAppContext::single();
        let (database, _directory) = testing::open_empty(&mut app);
        let (form, cx) = app.add_window_view({
            let database = database.clone();
            |window, cx| JobForm::new(database, window, cx)
        });
        form.update_in(cx, |form, window, cx| form.focus(window, cx));
        let fields = |cx: &mut gpui_kit::VisualTestContext| {
            form.read_with(cx, |form, cx| {
                (
                    form.title.read(cx).value().to_string(),
                    form.company.read(cx).value().to_string(),
                    form.shows_read(cx),
                )
            })
        };

        cx.simulate_input("Senior Rust Engineer at Cinder Labs\n\nWe build the ingest pipeline.");
        assert_eq!(
            fields(cx),
            ("Senior Rust Engineer".into(), "Cinder Labs".into(), true),
            "the description is where the cursor starts"
        );

        let title = form.read_with(cx, |form, _| form.title.clone());
        title.update_in(cx, |title, window, cx| {
            title.set_value("Rust Engineer", window, cx)
        });
        form.update_in(cx, |form, window, cx| form.focus(window, cx));
        cx.simulate_keystrokes("ctrl-a backspace");
        cx.simulate_input("Ledgerline is a B2B invoicing platform.");
        assert_eq!(
            fields(cx),
            ("Rust Engineer".into(), "Ledgerline".into(), true),
            "a field the user typed in stays theirs; one still guessed follows"
        );

        cx.simulate_keystrokes("ctrl-a backspace");
        assert_eq!(
            fields(cx),
            ("Rust Engineer".into(), String::new(), false),
            "a guess the description no longer gives goes"
        );
    }

    #[test]
    fn a_field_the_user_cleared_or_typed_the_guess_into_stays_theirs() {
        let mut app = TestAppContext::single();
        let (database, _directory) = testing::open_empty(&mut app);
        let (form, cx) = app.add_window_view({
            let database = database.clone();
            |window, cx| JobForm::new(database, window, cx)
        });
        let (title, company, description) = form.read_with(cx, |form, _| {
            (
                form.title.clone(),
                form.company.clone(),
                form.description.clone(),
            )
        });
        let focus_on = |field: &Entity<InputState>, cx: &mut gpui_kit::VisualTestContext| {
            field.update_in(cx, |field, window, cx| field.focus(window, cx))
        };
        form.update_in(cx, |form, window, cx| form.focus(window, cx));
        cx.simulate_input("Senior Rust Engineer at Cinder Labs");

        focus_on(&title, cx);
        cx.simulate_keystrokes("ctrl-a backspace");
        focus_on(&company, cx);
        cx.simulate_keystrokes("ctrl-a backspace");
        cx.simulate_input("Cinder Labs");
        description.update_in(cx, |description, window, cx| description.focus(window, cx));
        cx.simulate_input("\n\nNow hiring.");
        cx.simulate_keystrokes("ctrl-a backspace");
        cx.simulate_input("Senior Go Engineer at Ledgerline");

        let fields = form.read_with(cx, |form, cx| {
            (
                form.title.read(cx).value().to_string(),
                form.company.read(cx).value().to_string(),
                form.shows_read(cx),
            )
        });
        assert_eq!(
            fields,
            (String::new(), "Cinder Labs".to_owned(), false),
            "the title the user cleared stays empty, and the company they typed stays theirs"
        );
    }

    #[test]
    fn a_job_waits_while_the_form_says_why() {
        let mut app = TestAppContext::single();
        let (database, _directory) = testing::open_empty(&mut app);
        let (form, cx) = app.add_window_view({
            let database = database.clone();
            |window, cx| JobForm::new(database, window, cx)
        });
        let added = Rc::new(Cell::new(false));
        cx.update(|_, cx| {
            let added = added.clone();
            cx.subscribe(&form, move |_, event: &JobFormEvent, _| {
                added.set(matches!(event, JobFormEvent::Added(_)))
            })
            .detach();
        });
        form.update_in(cx, |form, window, cx| {
            form.fill("Rust Engineer", "Cinder Labs", "Rust.", window, cx);
            form.set_waiting(Some("Finding the facts.".into()), cx);
            form.add(cx);
        });
        testing::settle(cx, &database);
        assert!(!added.get(), "not while waiting");
        form.update(cx, |form, cx| {
            form.set_waiting(None, cx);
            form.add(cx);
        });
        testing::settle(cx, &database);
        assert!(added.get());
    }
}
