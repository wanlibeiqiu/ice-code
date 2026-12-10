use std::path::{Path, PathBuf};

use ice_code_server::local::Session;
use iced::{
    Center, Element, Fill, Padding, Size as Viewport, Subscription, Task, border,
    widget::{Space, Stack, button, column, container, row, text},
};
use shadcn_iced::{
    Icon,
    breadcrumb::breadcrumb,
    button::Size,
    icon::lucide,
    kbd::kbd,
    primitive::Pressable,
    resizable::{Axis, resizable},
};
use t3coder_core::orchestration::{
    ModelSelection, Project, Thread, ThreadMutation, ThreadSection, Workspace,
};
use time::OffsetDateTime;

use super::{
    backend::{self, Backend},
    brand,
    i18n::Locale,
    motion,
    settings::{self, Settings},
    style::{self, Appearance, ButtonStyle, Colors, Radius, ShadowLevel, TypeScale},
    titlebar,
    usage::{self, Usage},
    windows::Shortcut,
};

#[cfg(windows)]
pub(in crate::app) mod accessible;
mod agents;
mod checkout_watch;
mod composer;
mod details;
mod ellipsized;
mod file_actions;
pub(in crate::app) mod gallery;
#[cfg(test)]
mod interaction_tests;
mod navigation;
mod notifications;
mod picker;
pub(super) mod remote;
mod right_panel;
mod search;
pub(super) mod sidebar;
mod terminal;
mod thread_actions;
mod transcript;

pub(super) use right_panel::{SavedPanel, Surface};

const CONTENT_GUTTER: f32 = 24.0;
const INSET_MARGIN: f32 = 8.0;
const DETAILS_GAP: f32 = 16.0;
const RIGHT_HEADER_MIN_WIDTH: f32 = 280.0;
const DOCK_TOP_PAD: f32 = 8.0;
const DOCK_BOTTOM_PAD: f32 = 14.0;
const DRAFT_DOCK_FORWARD_MS: f32 = 220.0;
const DRAFT_DOCK_REVERSE_MS: f32 = 200.0;
const DRAFT_DOCK_PARAMS: motion::SpringParams =
    motion::SpringParams::with_exit_ms(DRAFT_DOCK_FORWARD_MS, DRAFT_DOCK_REVERSE_MS)
        .with_precision(0.002, 0.0);

struct DraftDock {
    spring: motion::Spring,
    /// Last observed conversation stage mode:
    /// - `None`: no conversation stage visible (startup / empty workspace / folder picker)
    /// - `Some(true)`: centered draft home
    /// - `Some(false)`: bottom-docked conversation
    stage_draft: Option<bool>,
    /// Project snapshot kept while fading out the exiting draft hero/starters during
    /// a `draft -> conversation` transition (covers switching from Project A draft directly
    /// to a thread in Project B).
    exiting_project: Option<Project>,
    /// Thread id kept while fading out the exiting conversation timeline during
    /// a reverse `conversation -> draft` transition (`+ New thread`).
    exiting_thread: Option<String>,
}

impl Default for DraftDock {
    fn default() -> Self {
        Self {
            spring: motion::Spring::settled(1.0, DRAFT_DOCK_PARAMS),
            stage_draft: None,
            exiting_project: None,
            exiting_thread: None,
        }
    }
}

impl DraftDock {
    fn is_animating(&self) -> bool {
        self.spring.is_active()
    }

    fn advance_motion(&mut self, dt: f32) {
        self.spring.step(dt);
        if self.spring.is_settled() {
            self.exiting_project = None;
            self.exiting_thread = None;
        }
    }

    /// Progress in `[0.0, 1.0]`: `0.0` = centered draft, `1.0` = bottom-docked conversation.
    fn progress(&self, is_draft: bool) -> f32 {
        let logical = if is_draft { 0.0 } else { 1.0 };
        self.spring.effective(logical).clamp(0.0, 1.0)
    }

    /// Synchronizes the draft ↔ conversation transition. Returns the timing parameters
    /// when a smooth transition started, or `None` when snapped / unchanged.
    fn sync(
        &mut self,
        has_stage: bool,
        is_draft: bool,
        previous_project: Option<&Project>,
        previous_thread: Option<&str>,
    ) -> Option<motion::SpringParams> {
        let target = if is_draft { 0.0 } else { 1.0 };
        if !has_stage {
            self.stage_draft = None;
            self.exiting_project = None;
            self.exiting_thread = None;
            self.spring.snap_to(target);
            return None;
        }
        match self.stage_draft {
            None => {
                self.stage_draft = Some(is_draft);
                self.exiting_project = None;
                self.exiting_thread = None;
                self.spring.snap_to(target);
                None
            }
            Some(was_draft) if was_draft == is_draft => None,
            Some(_) => {
                self.stage_draft = Some(is_draft);
                let params = if is_draft {
                    self.exiting_project = None;
                    self.exiting_thread = previous_thread.map(str::to_owned);
                    DRAFT_DOCK_PARAMS.exit()
                } else {
                    self.exiting_project = previous_project.cloned();
                    self.exiting_thread = None;
                    DRAFT_DOCK_PARAMS
                };
                if motion::is_enabled() {
                    self.spring.animate_to_with(target, params);
                    if self.spring.is_settled() {
                        self.exiting_project = None;
                        self.exiting_thread = None;
                        None
                    } else {
                        Some(params)
                    }
                } else {
                    self.exiting_project = None;
                    self.exiting_thread = None;
                    self.spring.snap_to(target);
                    None
                }
            }
        }
    }

    #[cfg(test)]
    fn set_progress_for_test(
        &mut self,
        is_draft: bool,
        progress: f32,
        exiting_project: Option<Project>,
        exiting_thread: Option<String>,
    ) {
        let clamped = progress.clamp(0.0, 1.0);
        self.stage_draft = Some(is_draft);
        self.exiting_project = exiting_project;
        self.exiting_thread = exiting_thread;
        self.spring.snap_to(clamped);
        let target = if is_draft { 0.0 } else { 1.0 };
        if (clamped - target).abs() > 0.002 {
            let params = if is_draft {
                DRAFT_DOCK_PARAMS.exit()
            } else {
                DRAFT_DOCK_PARAMS
            };
            self.spring.animate_to_with(target, params);
        }
    }
}

#[derive(Clone, Debug)]
pub(super) enum Message {
    Sidebar(sidebar::Message),
    Search(search::Event),
    RemoteSearch(
        String,
        Result<std::collections::BTreeMap<String, search::Hit>, String>,
    ),
    Picker(picker::Message),
    Composer(composer::Message),
    Gallery(gallery::Event),
    Transcript(transcript::Message),
    Agents(agents::Message),
    Details(details::Message),
    CheckoutChanged(PathBuf),
    RightPanel(right_panel::Message),
    Terminal(terminal::Message),
    ThreadActions(thread_actions::Message),
    Titlebar(titlebar::Message),
    Usage(usage::Message),
    Settings(settings::Message),
    ProjectOpened {
        path: PathBuf,
        result: Result<Box<Project>, String>,
    },
    FileOpened(Result<(), String>),
    DismissNotification(u64),
    Dismiss,
    Retry,
}

#[allow(clippy::large_enum_variant)]
pub(super) enum Action {
    Task(Task<Message>),
    Settings(settings::Action),
    Titlebar(titlebar::Message),
    ToggleFavorite(ModelSelection),
    Retry,
}

#[derive(Default)]
pub(super) struct Workbench {
    sidebar: sidebar::Sidebar,
    search: search::Search,
    search_motion: search::Motion,
    picker: Option<picker::Picker>,
    composer: composer::Composer,
    gallery: Option<gallery::Gallery>,
    transcript: transcript::Transcript,
    agents: agents::Agents,
    details: details::Details,
    right_panel: right_panel::Panel,
    terminal: terminal::Panel,
    history: navigation::History,
    thread_actions: thread_actions::ThreadActions,
    notifications: notifications::Notifications,
    usage: Usage,
    requested: Option<PathBuf>,
    project: Option<Project>,
    thread: Option<String>,
    error: Option<String>,
    draft_dock: DraftDock,
}

impl Workbench {
    pub(super) fn set_modifiers(&mut self, modifiers: iced::keyboard::Modifiers) {
        self.composer.command_modifier = modifiers.command();
        self.sidebar
            .hold_jump_modifier(modifiers == iced::keyboard::Modifiers::COMMAND);
    }

    pub(super) fn restore(&mut self, settings: &Settings) {
        self.right_panel.restore(settings.right_panel_tabs());
        self.details.restore(settings.preferences.show_details);
        self.usage.restore(settings.usage_preferences().clone());
        self.usage.restore_prices(settings.usage_config());
    }

    pub(super) fn saved_right_panel(&self, workspace: &Workspace) -> Vec<SavedPanel> {
        self.right_panel.saved(workspace)
    }

    pub(super) fn is_animating(&self) -> bool {
        self.sidebar.is_animating()
            || self.search_motion.is_animating()
            || self.composer.is_animating()
            || self
                .gallery
                .as_ref()
                .is_some_and(gallery::Gallery::is_animating)
            || self.transcript.is_animating()
            || self.agents.is_animating()
            || self.details.is_animating()
            || self.right_panel.is_animating()
            || self.terminal.is_animating()
            || self.usage.is_animating()
            || self.draft_dock.is_animating()
    }

    pub(super) fn advance_motion(&mut self, dt: f32) {
        self.sidebar.advance_motion(dt);
        self.search_motion.advance_motion(dt);
        self.composer.advance_motion(dt);
        if let Some(gallery) = &mut self.gallery {
            gallery.advance_motion(dt);
            if gallery.is_dismissed() {
                self.gallery = None;
            }
        }
        self.transcript.advance_motion(dt);
        self.agents.advance_motion(dt);
        self.details.advance_motion(dt);
        self.right_panel.advance_motion(dt);
        self.terminal.advance_motion(dt);
        self.usage.advance_motion(dt);
        let had_exiting_thread = self.draft_dock.exiting_thread.is_some();
        self.draft_dock.advance_motion(dt);
        if had_exiting_thread && self.draft_dock.exiting_thread.is_none() && self.thread.is_none() {
            self.transcript.reset();
        }
    }

    fn search_snapshot(&self) -> (Option<(String, usize)>, Option<search::Search>) {
        let find = match &self.search {
            search::Search::Find { query, index } => Some((query.clone(), *index)),
            _ => None,
        };
        let palette = self.search.is_palette().then(|| self.search.clone());
        (find, palette)
    }

    fn close_search(&mut self) {
        let (was_find, was_palette) = self.search_snapshot();
        self.search = search::Search::Closed;
        self.search_motion
            .transition(was_find, was_palette, false, &self.search);
    }

    pub(super) fn subscription(
        &self,
        state: &Backend,
        show_details: bool,
    ) -> Subscription<Message> {
        let details_default = self.details_default(show_details);
        Subscription::batch([
            self.sidebar
                .subscription(&state.workspace)
                .map(Message::Sidebar),
            if state.session.is_some()
                && (self.details.visible(details_default) || self.right_panel.diff_visible())
            {
                self.checkout_path(state)
                    .map_or_else(Subscription::none, |path| {
                        Subscription::run_with(path.to_owned(), |path| {
                            checkout_watch::changes(path)
                        })
                    })
            } else {
                Subscription::none()
            },
        ])
    }

    fn is_project_draft(&self) -> bool {
        self.project.is_some()
            && self.thread.is_none()
            && self.composer.pending().is_none()
            && !self.agents.active()
    }

    fn details_default(&self, show_details: bool) -> bool {
        show_details && !self.is_project_draft()
    }

    fn sync_draft_dock(
        &mut self,
        previous_project: Option<&Project>,
        previous_thread: Option<&str>,
        details_sync: Option<(bool, bool, f32)>,
    ) {
        let has_stage = self.project.is_some() && self.picker.is_none();
        let is_draft = self.is_project_draft();
        if let Some(params) =
            self.draft_dock
                .sync(has_stage, is_draft, previous_project, previous_thread)
            && let Some((show_details, prev_visible, prev_progress)) = details_sync
        {
            let now_visible = self.details.visible(self.details_default(show_details));
            if prev_visible != now_visible {
                self.details
                    .transition_to(prev_progress, now_visible, params);
            }
        }
        if self.thread.is_none() && self.draft_dock.exiting_thread.is_none() {
            self.transcript.reset();
        }
    }

    fn checkout_path<'a>(&'a self, state: &'a Backend) -> Option<&'a Path> {
        let thread = self
            .thread
            .as_ref()
            .and_then(|id| state.workspace.threads.get(id));
        conversation_directory(self.project.as_ref(), thread)
    }

    pub(super) fn current_path(&self) -> Option<&Path> {
        self.requested
            .as_deref()
            .or_else(|| self.project.as_ref().map(|project| project.root.as_path()))
    }

    pub(super) fn open(&mut self, path: PathBuf, backend: &Backend) -> Task<Message> {
        self.sidebar.dismiss();
        if self.current_path() == Some(path.as_path()) && self.project.is_some() {
            self.picker = None;
            return Task::none();
        }
        self.project = None;
        self.thread = None;
        self.requested = Some(path);
        self.picker = None;
        self.error = None;
        self.composer.select(None, None);
        self.transcript.reset();
        self.agents.reset();
        self.sync_draft_dock(None, None, None);
        Task::batch([
            self.details
                .sync(None, None, backend.session.as_ref(), false)
                .map(Message::Details),
            self.terminal
                .sync(None, backend.session.as_ref())
                .map(Message::Terminal),
            self.right_panel
                .sync(None, backend.session.as_ref(), &backend.workspace)
                .map(Message::RightPanel),
            self.connect(backend),
        ])
    }

    pub(super) fn connect(&self, state: &Backend) -> Task<Message> {
        let usage = if self.usage.is_open() && state.session.is_some() {
            Task::done(Message::Usage(usage::Message::Refresh))
        } else {
            Task::none()
        };
        let (Some(path), Some(session)) = (self.requested.clone(), state.session.clone()) else {
            return usage;
        };
        let cwd = std::env::current_dir().unwrap_or_default();
        let lookup = path.clone();
        Task::batch([
            usage,
            Task::perform(
                backend::blocking(move || session.open_project(&lookup, &cwd).map(Box::new)),
                move |result| Message::ProjectOpened { path, result },
            ),
        ])
    }

    pub(super) fn sync(&mut self, state: &Backend) -> Task<Message> {
        let previous_project = self.project.clone();
        let previous_thread = self.thread.clone();
        let task = self.sync_inner(state, false);
        self.sync_draft_dock(previous_project.as_ref(), previous_thread.as_deref(), None);
        task
    }

    fn sync_inner(&mut self, state: &Backend, keep_exiting_transcript: bool) -> Task<Message> {
        if let Some(project) = &self.project
            && let Some(updated) = state.workspace.projects.get(&project.id)
        {
            self.project = Some(updated.clone());
        }
        if self.project.is_none() && self.requested.is_none() {
            let now = OffsetDateTime::now_utc();
            let active = state
                .workspace
                .threads
                .values()
                .filter(|thread| {
                    !thread.is_side_chat()
                        && !matches!(
                            thread.section(now, false),
                            ThreadSection::Archived | ThreadSection::Snoozed
                        )
                })
                .max_by_key(|thread| thread.activity_at(now));
            self.project = active
                .and_then(|thread| state.workspace.projects.get(&thread.project_id))
                .or_else(|| sidebar::recent_project(&state.workspace, now, None))
                .cloned();
            self.thread = active.map(|thread| thread.id.clone());
            self.record_location();
        }
        let thread = self
            .thread
            .as_ref()
            .and_then(|id| state.workspace.threads.get(id));
        self.composer.select(
            self.project.as_ref().map(|project| project.id.as_str()),
            self.thread.as_deref(),
        );
        self.composer.sync(thread, &state.workspace);
        let preserve_transcript = keep_exiting_transcript
            || (thread.is_none() && self.draft_dock.exiting_thread.is_some());
        if state.remote.is_some() {
            return if preserve_transcript {
                Task::none()
            } else {
                self.transcript.sync_remote(thread).map(Message::Transcript)
            };
        }
        let terminal_target =
            self.project
                .as_ref()
                .zip(self.composer.thread_id())
                .map(|(project, id)| {
                    let path = thread
                        .and_then(|thread| thread.metadata.worktree_path.as_deref())
                        .unwrap_or(&project.root);
                    (id, path)
                });
        let surface_target = self
            .project
            .as_ref()
            .zip(self.composer.thread_id())
            .map(|(project, thread)| (project.id.as_str(), thread));
        Task::batch([
            self.usage
                .sync_source_scope(
                    state
                        .workspace
                        .environment_preferences
                        .include_other_provider_usage,
                    state.session.as_ref(),
                )
                .map(Message::Usage),
            if preserve_transcript {
                Task::none()
            } else {
                self.transcript
                    .sync(
                        thread,
                        conversation_directory(self.project.as_ref(), thread),
                    )
                    .map(Message::Transcript)
            },
            self.details
                .sync(
                    self.project.as_ref(),
                    thread,
                    state.session.as_ref(),
                    self.draft_dock.is_animating(),
                )
                .map(Message::Details),
            self.terminal
                .sync(terminal_target, state.session.as_ref())
                .map(Message::Terminal),
            self.right_panel
                .sync(surface_target, state.session.as_ref(), &state.workspace)
                .map(Message::RightPanel),
        ])
    }

    pub(super) fn find_bar_open(&self) -> bool {
        matches!(self.search, search::Search::Find { .. })
    }

    pub(super) fn usage_open(&self) -> bool {
        self.usage.is_open()
    }

    pub(super) fn shortcut(
        &self,
        shortcut: Shortcut,
        state: &Backend,
        settings: &Settings,
    ) -> Option<Message> {
        if self.usage.is_open() {
            return self.usage.shortcut(shortcut).map(Message::Usage);
        }
        let sidebar = match shortcut {
            Shortcut::Find
                if self.thread.is_some() && !self.agents.active() && self.picker.is_none() =>
            {
                return Some(Message::Search(search::Event::Find));
            }
            Shortcut::Find => return None,
            Shortcut::Palette if matches!(self.search, search::Search::Palette(_)) => {
                return Some(Message::Search(search::Event::Close));
            }
            Shortcut::FilePicker if matches!(self.search, search::Search::Files(_)) => {
                return Some(Message::Search(search::Event::Close));
            }
            Shortcut::FilePicker => return Some(Message::Search(search::Event::Files)),
            Shortcut::Palette => return Some(Message::Search(search::Event::Palette)),
            Shortcut::Search => sidebar::Message::FocusSearch,
            Shortcut::NewThread => sidebar::Message::NewThread,
            Shortcut::OpenFolder => sidebar::Message::OpenFolder,
            Shortcut::Settings => sidebar::Message::Settings,
            Shortcut::Usage => sidebar::Message::Usage,
            Shortcut::Back => sidebar::Message::Back,
            Shortcut::Forward => sidebar::Message::Forward,
            Shortcut::Details if self.picker.is_none() && self.project.is_some() => {
                return Some(Message::Details(details::Message::Toggle));
            }
            Shortcut::Details => return None,
            Shortcut::Terminal if self.picker.is_none() && self.project.is_some() => {
                return Some(Message::Terminal(terminal::Message::Toggle));
            }
            Shortcut::Terminal => return None,
            Shortcut::Surface(surface)
                if self.right_panel.layout() != right_panel::Layout::Closed
                    && self.right_panel.active().is_none()
                    && self.right_panel_availability(state).allows(surface) =>
            {
                return Some(Message::RightPanel(right_panel::Message::Open(surface)));
            }
            Shortcut::Surface(_) => return None,
            Shortcut::NumberedJump(index) if self.can_jump() => self
                .sidebar
                .jump(index, &self.sidebar_view(state, settings))?,
            Shortcut::ModelPicker | Shortcut::NumberedJump(_) | Shortcut::ModelPickerStep(_) => {
                if self.picker.is_some() || self.agents.active() {
                    return None;
                }
                return self.composer.shortcut(shortcut).map(Message::Composer);
            }
            Shortcut::Escape => return Some(Message::Dismiss),
            Shortcut::UsageMetric(_) | Shortcut::UsagePeriod(_) => return None,
        };
        Some(Message::Sidebar(sidebar))
    }

    pub(super) fn update(
        &mut self,
        message: Message,
        state: &Backend,
        settings: &mut Settings,
    ) -> Action {
        let previous_project = self.project.clone();
        let previous_thread = self.thread.clone();
        let prev_details_default = self.details_default(settings.preferences.show_details);
        let prev_details_visible = self.details.visible(prev_details_default);
        let prev_details_progress = self.details.progress(prev_details_default);
        let action = self.update_inner(message, state, settings);
        self.sync_draft_dock(
            previous_project.as_ref(),
            previous_thread.as_deref(),
            Some((
                settings.preferences.show_details,
                prev_details_visible,
                prev_details_progress,
            )),
        );
        action
    }

    fn update_inner(
        &mut self,
        message: Message,
        state: &Backend,
        settings: &mut Settings,
    ) -> Action {
        let old_layout = self.right_panel.layout();
        let resized = matches!(
            message,
            Message::RightPanel(right_panel::Message::Resize(_))
        );
        let task = match message {
            Message::Gallery(event) => self.update_gallery(event),
            Message::Settings(message) => {
                let before = settings.preferences.show_details;
                let provider_saved = matches!(
                    &message,
                    settings::Message::Provider(settings::providers::Message::Saved(
                        Some(_),
                        Ok(())
                    ))
                );
                let action = settings.update(message);
                if before != settings.preferences.show_details {
                    self.details.use_preference(
                        self.details_default(before),
                        self.details_default(settings.preferences.show_details),
                    );
                }
                if provider_saved {
                    return Action::Task(
                        self.usage
                            .reload_sources(state.session.as_ref())
                            .map(Message::Usage),
                    );
                }
                return Action::Settings(action);
            }
            Message::RemoteSearch(..) => Task::none(),
            Message::Search(search::Event::Choose(action)) => {
                self.close_search();
                return Action::Task(Task::done(Message::Sidebar(action)));
            }
            Message::Search(search::Event::OpenFile(path)) => {
                if matches!(self.search, search::Search::Files(_))
                    && let Some(session) = &state.session
                {
                    self.close_search();
                    self.right_panel
                        .show_project_file(session, path.into())
                        .map(Message::RightPanel)
                } else {
                    Task::none()
                }
            }
            Message::Search(event) => {
                let (was_find, was_palette) = self.search_snapshot();
                let animate_palette_close = matches!(event, search::Event::Close);
                let task = self.search.update(
                    event,
                    self.project.as_ref(),
                    state.remote.is_some(),
                    self.thread
                        .as_ref()
                        .and_then(|id| state.workspace.threads.get(id)),
                );
                self.search_motion.transition(
                    was_find,
                    was_palette,
                    animate_palette_close,
                    &self.search,
                );
                task
            }
            Message::Sidebar(sidebar::Message::Match(id, message)) => {
                let select = self.select_thread_by_id(id, state, settings.locale());
                select.chain(Task::done(Message::Transcript(transcript::Message::Jump(
                    message,
                ))))
            }
            Message::Sidebar(message) => match self.sidebar.update(message) {
                sidebar::Action::Update(command) => {
                    return Action::Settings(settings::Action::DesktopUpdate(command));
                }
                sidebar::Action::Settings => {
                    self.composer.close_picker();
                    settings.show(None);
                    Task::none()
                }
                sidebar::Action::ProjectSettings(id) => {
                    if let Some(project) = state.workspace.projects.get(&id) {
                        self.composer.close_picker();
                        settings.show(Some(project));
                    }
                    Task::none()
                }
                sidebar::Action::Usage => {
                    self.composer.close_picker();
                    self.usage.show(state.session.as_ref()).map(Message::Usage)
                }
                sidebar::Action::Task(task) => task.map(Message::Sidebar),
                sidebar::Action::History { forward } => {
                    let location = self.history.step(forward);
                    match location {
                        Some(location) => match state.workspace.projects.get(&location.project) {
                            Some(project) => {
                                let thread = location
                                    .thread
                                    .filter(|id| state.workspace.threads.contains_key(id));
                                self.activate(project.clone(), thread, state)
                            }
                            None => Task::none(),
                        },
                        None => Task::none(),
                    }
                }
                sidebar::Action::OpenFolder => {
                    self.sidebar.dismiss();
                    self.composer.close_picker();
                    let cwd = std::env::current_dir().unwrap_or_default();
                    let (picker, task) = match &state.remote {
                        Some(remote) => picker::Picker::remote(remote.clone()),
                        None => {
                            picker::Picker::new(self.current_path().unwrap_or(&cwd), cwd.clone())
                        }
                    };
                    self.picker = Some(picker);
                    task.map(Message::Picker)
                }
                sidebar::Action::NewThread => match self.project.clone() {
                    Some(project) => self.select(project, None, state),
                    None => Task::none(),
                },
                sidebar::Action::NewThreadForProject(id) => match state.workspace.projects.get(&id)
                {
                    Some(project) => self.select(project.clone(), None, state),
                    None => Task::none(),
                },
                sidebar::Action::InspectBranch(project_id) => {
                    state.session.as_ref().map_or_else(Task::none, |session| {
                        self.thread_actions
                            .inspect_branch(session, project_id)
                            .map(Message::ThreadActions)
                    })
                }
                sidebar::Action::DiscardDraft {
                    project_id,
                    draft_id,
                } => {
                    if self.composer.discard_draft(project_id, &draft_id) {
                        self.sync_inner(state, false)
                    } else {
                        Task::none()
                    }
                }
                sidebar::Action::ThreadMutation {
                    thread_id,
                    mutation,
                } => state.session.as_ref().map_or_else(Task::none, |session| {
                    self.thread_actions
                        .mutate(session, thread_id, mutation)
                        .map(Message::ThreadActions)
                }),
                sidebar::Action::RegenerateTitle(thread_id) => {
                    if state.session.is_some() || state.remote.is_some() {
                        self.thread_actions
                            .regenerate(state, thread_id, settings.title_model.clone())
                            .map(Message::ThreadActions)
                    } else {
                        self.notifications.show_warning_message(
                            settings.locale().workbench().connect_workspace_regenerate,
                        );
                        Task::none()
                    }
                }
                sidebar::Action::Project(id) => match state.workspace.projects.get(&id) {
                    Some(project) => self.select(project.clone(), None, state),
                    None => Task::none(),
                },
                sidebar::Action::Thread(id) => match state
                    .workspace
                    .threads
                    .get(&id)
                    .and_then(|thread| state.workspace.projects.get(&thread.project_id))
                {
                    Some(project) => self.select(project.clone(), Some(id), state),
                    None => Task::none(),
                },
            },
            Message::Picker(message) => {
                let Some(picker) = &mut self.picker else {
                    return Action::Task(Task::none());
                };
                match picker.update(message, state.session.as_ref()) {
                    picker::Action::None => Task::none(),
                    picker::Action::Task(task) => task.map(Message::Picker),
                    picker::Action::Open(path) => self.open(path, state),
                    picker::Action::Prepared(project) => self.select(*project, None, state),
                    picker::Action::Cancel => {
                        self.picker = None;
                        Task::none()
                    }
                }
            }
            Message::Composer(message) => {
                return self.update_composer(message, state, settings);
            }
            Message::ThreadActions(message) => {
                match self.thread_actions.update(message, settings.locale()) {
                    Some(thread_actions::Action::OpenFork { source, target })
                        if self.thread.as_deref() == Some(&source)
                            && !self.agents.active()
                            && self.picker.is_none() =>
                    {
                        self.project.clone().map_or_else(Task::none, |project| {
                            self.select(project, Some(target), state)
                        })
                    }
                    Some(thread_actions::Action::Leave(leaving))
                        if self.thread.as_deref() == Some(&leaving) =>
                    {
                        let Some(project) = self.project.clone() else {
                            return Action::Task(Task::none());
                        };
                        let now = OffsetDateTime::now_utc();
                        let next = state
                            .workspace
                            .threads
                            .values()
                            .filter(|thread| {
                                !thread.is_side_chat()
                                    && thread.project_id == project.id
                                    && thread.id != leaving
                            })
                            .filter(|thread| {
                                matches!(
                                    thread.section(now, settings.preferences.auto_settle_threads),
                                    ThreadSection::Pinned | ThreadSection::Active
                                )
                            })
                            .max_by_key(|thread| thread.activity_at(now))
                            .map(|thread| thread.id.clone());
                        let project = if next.is_none() {
                            sidebar::recent_project(&state.workspace, now, Some(&leaving))
                                .cloned()
                                .unwrap_or(project)
                        } else {
                            project
                        };
                        self.select(project, next, state)
                    }
                    Some(thread_actions::Action::Failed { title, detail }) => {
                        self.notifications.show_error_message(title, detail);
                        Task::none()
                    }
                    Some(thread_actions::Action::TitleRegenerated) => {
                        self.notifications.show_information_message(
                            settings.locale().workbench().title_regenerated,
                        );
                        Task::none()
                    }
                    _ => Task::none(),
                }
            }
            Message::Usage(message) => {
                let task = self
                    .usage
                    .update(message, state.session.as_ref())
                    .map(Message::Usage);
                settings.save_usage_preferences(self.usage.preferences());
                if let Some(error) = settings.take_error() {
                    self.show_settings_error(error, settings.locale());
                }
                task
            }
            Message::Dismiss if !matches!(self.search, search::Search::Closed) => {
                self.close_search();
                Task::none()
            }
            Message::Dismiss => {
                if !self.sidebar.dismiss() && !self.agents.dismiss() && !self.transcript.dismiss() {
                    self.picker = None;
                }
                Task::none()
            }
            Message::DismissNotification(id) => {
                self.notifications.dismiss(id);
                Task::none()
            }
            Message::Transcript(transcript::Message::Inspect(selection)) => {
                self.open_gallery(selection, false)
            }
            Message::Agents(agents::Message::Transcript(transcript::Message::Inspect(
                selection,
            ))) => self.open_gallery(selection, true),
            Message::FileOpened(result) => {
                if let Err(error) = result {
                    self.notifications.show_error_message(
                        settings.locale().workbench().could_not_open_file,
                        error,
                    );
                }
                Task::none()
            }
            Message::Transcript(transcript::Message::OpenVisualization(document))
            | Message::Agents(agents::Message::Transcript(
                transcript::Message::OpenVisualization(document),
            )) => Task::perform(
                crate::app::backend::blocking(move || document.open()),
                Message::FileOpened,
            ),
            Message::Transcript(transcript::Message::OpenFileInEditor(link))
            | Message::Agents(agents::Message::Transcript(
                transcript::Message::OpenFileInEditor(link),
            )) => self.open_file_in_editor(link, settings.locale()),
            Message::Transcript(transcript::Message::RevealFile(path))
            | Message::Agents(agents::Message::Transcript(transcript::Message::RevealFile(path))) => {
                Task::perform(file_actions::Open::Reveal.run(path), Message::FileOpened)
            }
            Message::Transcript(transcript::Message::OpenLink(link))
            | Message::Agents(agents::Message::Transcript(transcript::Message::OpenLink(link))) => {
                self.open_transcript_link(
                    &link,
                    state,
                    settings.preferences.pull_requests_in_app,
                    settings.locale(),
                )
            }
            Message::Transcript(transcript::Message::Fork { thread_id, run_id }) => {
                if self.thread.as_deref() == Some(&thread_id)
                    && let Some(session) = state.session.as_ref()
                {
                    self.thread_actions
                        .fork(session, thread_id, run_id)
                        .map(Message::ThreadActions)
                } else {
                    Task::none()
                }
            }
            Message::Transcript(message) => {
                let thread = self
                    .thread
                    .as_ref()
                    .and_then(|id| state.workspace.threads.get(id));
                self.transcript
                    .update(message, thread, state.session.as_ref())
                    .map(Message::Transcript)
            }
            Message::Agents(message) => {
                let returning = self.agents.active()
                    && matches!(&message, agents::Message::Open(path) if path.is_empty());
                if matches!(&message, agents::Message::Toggle | agents::Message::Open(_)) {
                    self.sidebar.dismiss();
                    self.composer.close_picker();
                }
                let parent = self
                    .thread
                    .as_ref()
                    .and_then(|id| state.workspace.threads.get(id));
                let agent = self
                    .agents
                    .update(
                        message,
                        parent,
                        state.session.as_ref(),
                        conversation_directory(self.project.as_ref(), parent),
                        state.remote.as_ref(),
                    )
                    .map(Message::Agents);
                if returning {
                    Task::batch([agent, self.transcript.resume().map(Message::Transcript)])
                } else {
                    agent
                }
            }
            Message::Details(details::Message::Agents(details::agents::Message::Select(id))) => {
                let parent = self
                    .thread
                    .as_ref()
                    .and_then(|id| state.workspace.threads.get(id));
                let choices = self.details.known_agents(parent);
                let path = agents::path_to(&id, &choices);
                if path.is_empty() {
                    Task::none()
                } else {
                    self.agents
                        .update(
                            agents::Message::Open(path),
                            parent,
                            state.session.as_ref(),
                            conversation_directory(self.project.as_ref(), parent),
                            state.remote.as_ref(),
                        )
                        .map(Message::Agents)
                }
            }
            Message::CheckoutChanged(path) => {
                if self.checkout_path(state) == Some(path.as_path()) {
                    let details_default = self.details_default(settings.preferences.show_details);
                    let details = if self.details.visible(details_default) {
                        self.details.refresh().map(Message::Details)
                    } else {
                        Task::none()
                    };
                    Task::batch([
                        details,
                        self.right_panel
                            .refresh_diff(state.session.as_ref())
                            .map(Message::RightPanel),
                    ])
                } else {
                    Task::none()
                }
            }
            Message::Details(details::Message::OpenDiff) => self.update_right_panel(
                right_panel::Message::Open(Surface::Diff),
                state,
                settings.preferences.appearance,
            ),
            Message::Details(message) => {
                let details_default = self.details_default(settings.preferences.show_details);
                self.details
                    .update(message, details_default, state.session.as_ref())
                    .map(Message::Details)
            }
            Message::RightPanel(message) => {
                if let Some(path) = self.right_panel.chat_mention(&message) {
                    self.composer.append_file(path).map(Message::Composer)
                } else {
                    self.update_right_panel(message, state, settings.preferences.appearance)
                }
            }
            Message::Terminal(message) => {
                if matches!(message, terminal::Message::Toggle) && self.picker.is_some() {
                    return Action::Task(Task::none());
                }
                if matches!(message, terminal::Message::Toggle) {
                    self.composer.close_picker();
                }
                let previous_dock = self.terminal.dock();
                let task = self
                    .terminal
                    .update(
                        message,
                        state.session.as_ref(),
                        settings.preferences.appearance,
                    )
                    .map(Message::Terminal);
                if previous_dock == Some(terminal::Dock::Right)
                    && self.terminal.dock() != Some(terminal::Dock::Right)
                {
                    let (panel, _) = self.right_panel.close(
                        Surface::Terminal,
                        state.session.as_ref(),
                        &state.workspace,
                    );
                    Task::batch([task, panel.map(Message::RightPanel)])
                } else {
                    task
                }
            }
            Message::Titlebar(message) => return Action::Titlebar(message),
            Message::ProjectOpened { path, result } if self.requested.as_ref() == Some(&path) => {
                match result {
                    Ok(project) => {
                        let now = OffsetDateTime::now_utc();
                        let thread = state
                            .workspace
                            .threads
                            .values()
                            .filter(|thread| {
                                !thread.is_side_chat()
                                    && thread.project_id == project.id
                                    && !matches!(
                                        thread.section(now, false),
                                        ThreadSection::Archived | ThreadSection::Snoozed
                                    )
                            })
                            .max_by_key(|thread| thread.activity_at(now))
                            .map(|thread| thread.id.clone());
                        self.select(*project, thread, state)
                    }
                    Err(error) => {
                        self.error = Some(error);
                        Task::none()
                    }
                }
            }
            Message::ProjectOpened { .. } => Task::none(),
            Message::Retry => return Action::Retry,
        };
        if (old_layout != self.right_panel.layout() || resized)
            && self.right_panel.layout() != right_panel::Layout::Expanded
        {
            return Action::Task(Task::batch([
                task,
                self.transcript.resume().map(Message::Transcript),
            ]));
        }
        Action::Task(task)
    }

    fn select(
        &mut self,
        project: Project,
        thread: Option<String>,
        state: &Backend,
    ) -> Task<Message> {
        self.history.visit(navigation::Location {
            project: project.id.clone(),
            thread: thread.clone(),
        });
        self.activate(project, thread, state)
    }

    fn activate(
        &mut self,
        project: Project,
        thread: Option<String>,
        state: &Backend,
    ) -> Task<Message> {
        self.sidebar.dismiss();
        let mark_read = thread
            .as_ref()
            .and_then(|id| state.workspace.threads.get(id))
            .filter(|thread| thread.metadata.unread)
            .and_then(|thread| {
                state.session.as_ref().map(|session| {
                    self.thread_actions
                        .mutate(session, thread.id.clone(), ThreadMutation::SetUnread(false))
                        .map(Message::ThreadActions)
                })
            })
            .unwrap_or_else(Task::none);
        self.requested = None;
        self.picker = None;
        self.error = None;
        let focus = if thread.is_none() {
            self.composer.focus().map(Message::Composer)
        } else {
            Task::none()
        };
        let agent_was_active = self.agents.active();
        self.agents.reset();
        if self
            .project
            .as_ref()
            .is_some_and(|current| current.id == project.id)
            && self.thread == thread
        {
            return if agent_was_active {
                Task::batch([self.sync_inner(state, false), focus, mark_read])
            } else {
                Task::batch([focus, mark_read])
            };
        }
        let keep_exiting_transcript = motion::is_enabled()
            && self.project.is_some()
            && self.thread.is_some()
            && thread.is_none();
        self.search = search::Search::Closed;
        self.search_motion.snap_closed();
        self.project = Some(project);
        self.thread = thread;
        if !keep_exiting_transcript {
            self.transcript.reset();
        }
        Task::batch([
            self.sync_inner(state, keep_exiting_transcript),
            focus,
            mark_read,
        ])
    }

    fn record_location(&mut self) {
        if let Some(project) = &self.project {
            self.history.visit(navigation::Location {
                project: project.id.clone(),
                thread: self.thread.clone(),
            });
        }
    }

    pub(super) fn open_thread_from_settings(
        &mut self,
        id: String,
        state: &Backend,
        locale: Locale,
    ) -> Task<Message> {
        let previous_project = self.project.clone();
        let previous_thread = self.thread.clone();
        let task = self.select_thread_by_id(id, state, locale);
        self.sync_draft_dock(previous_project.as_ref(), previous_thread.as_deref(), None);
        task
    }

    fn select_thread_by_id(
        &mut self,
        id: String,
        state: &Backend,
        locale: Locale,
    ) -> Task<Message> {
        let project = state
            .workspace
            .threads
            .get(&id)
            .and_then(|thread| state.workspace.projects.get(&thread.project_id));
        if let Some(project) = project {
            self.select(project.clone(), Some(id), state)
        } else {
            self.show_settings_error(
                locale.workbench().archived_thread_unavailable.into(),
                locale,
            );
            Task::none()
        }
    }

    pub(super) fn mutate_thread_from_settings(
        &mut self,
        id: String,
        mutation: ThreadMutation,
        state: &Backend,
        locale: Locale,
    ) -> Task<Message> {
        if let Some(session) = &state.session {
            self.thread_actions
                .mutate(session, id, mutation)
                .map(Message::ThreadActions)
        } else {
            self.show_settings_error(locale.updates().local_service_unavailable.into(), locale);
            Task::none()
        }
    }

    pub(super) fn show_settings_error(&mut self, error: String, locale: Locale) {
        self.notifications
            .show_error_message(locale.workbench().settings_title, error);
    }

    pub(super) fn language_changed(
        &mut self,
        id: &'static str,
        session: Option<&Session>,
    ) -> Task<Message> {
        self.right_panel
            .language_changed(id, session)
            .map(Message::RightPanel)
    }

    pub(super) fn notify_completed_turns(&mut self, threads: &[String], locale: Locale) {
        for title in threads {
            self.notifications
                .show_information_message(&locale.turn_completed_notice(title));
        }
    }

    fn update_right_panel(
        &mut self,
        message: right_panel::Message,
        state: &Backend,
        appearance: Appearance,
    ) -> Task<Message> {
        if matches!(
            message,
            right_panel::Message::Open(_) | right_panel::Message::Select(_)
        ) {
            self.composer.close_picker();
        }
        let (panel, terminal) =
            self.right_panel
                .update(message, state.session.as_ref(), &state.workspace);
        let dock = self.terminal.dock();
        let right = Some(terminal::Dock::Right);
        let action = match terminal {
            Some(right_panel::TerminalAction::Show) if dock != right => {
                Some(terminal::Message::OpenRight)
            }
            Some(right_panel::TerminalAction::Hide) if dock == right => {
                Some(terminal::Message::Hide)
            }
            _ => None,
        };
        let terminal = action.map_or_else(Task::none, |message| {
            self.terminal
                .update(message, state.session.as_ref(), appearance)
                .map(Message::Terminal)
        });
        Task::batch([panel.map(Message::RightPanel), terminal])
    }

    fn open_file_in_editor(&mut self, link: file_actions::Link, locale: Locale) -> Task<Message> {
        let wt = locale.workbench();
        let Some(editor) = self.details.preferred_editor().cloned() else {
            self.notifications
                .show_error_message(wt.could_not_open_file, wt.no_supported_editor.into());
            return Task::none();
        };
        Task::perform(
            backend::blocking(move || editor.open_at(&link.absolute, &link.position)),
            Message::FileOpened,
        )
    }

    fn open_transcript_link(
        &mut self,
        link: &str,
        state: &Backend,
        in_app_pull_requests: bool,
        locale: Locale,
    ) -> Task<Message> {
        let parsed = url::Url::parse(link);
        if let Ok(url) = &parsed
            && matches!(url.scheme(), "https" | "http")
        {
            if in_app_pull_requests
                && let Some(session) = &state.session
                && let Some(task) = self.right_panel.show_pull_request_link(session, url)
            {
                return task.map(Message::RightPanel);
            }
            if let Err(error) = open::that_detached(url.as_str()) {
                self.notifications
                    .show_error_message(locale.workbench().could_not_open_link, error.to_string());
            }
            return Task::none();
        }
        let (Some(project), Some(session)) = (&self.project, &state.session) else {
            return Task::none();
        };
        let checkout = self.checkout_path(state);
        let Some(target) = file_actions::Link::resolve(link, checkout.unwrap_or(&project.root))
        else {
            return Task::none();
        };
        let Some(path) = target.relative else {
            return self.open_file_in_editor(target, locale);
        };
        self.right_panel
            .show_project_file(session, path)
            .map(Message::RightPanel)
    }

    pub(super) fn gallery_open(&self) -> bool {
        self.gallery.as_ref().is_some_and(gallery::Gallery::is_open)
    }

    fn open_gallery(&mut self, selection: gallery::Selection, agent: bool) -> Task<Message> {
        if selection.current().is_none() {
            return Task::none();
        }
        let (gallery, capture) = gallery::Gallery::open(selection, agent);
        self.gallery = Some(gallery);
        Task::batch([capture.map(Message::Gallery), self.load_gallery_image(true)])
    }

    fn update_gallery(&mut self, event: gallery::Event) -> Task<Message> {
        let Some(gallery) = &mut self.gallery else {
            return Task::none();
        };
        match event {
            gallery::Event::Close => {
                if !gallery.close() {
                    self.gallery = None;
                }
            }
            gallery::Event::Backdrop(request, handle) => gallery.backdrop(request, handle),
            gallery::Event::Step(forward) => {
                gallery.selection.step(forward);
                return self.load_gallery_image(false);
            }
            gallery::Event::Retry => return self.load_gallery_image(true),
            gallery::Event::Reveal => {
                if let Some(gallery::Item {
                    source: gallery::Source::Attachment(path),
                    ..
                }) = gallery.selection.current()
                    && let Some(parent) = path.parent()
                {
                    let _ = open::that_detached(parent);
                }
            }
        }
        Task::none()
    }

    fn load_gallery_image(&mut self, retry: bool) -> Task<Message> {
        let Some(gallery) = &self.gallery else {
            return Task::none();
        };
        let Some(gallery::Item {
            source: gallery::Source::Markdown(source),
            ..
        }) = gallery.selection.current()
        else {
            return Task::none();
        };
        if gallery.agent {
            self.agents
                .transcript
                .images
                .load(source, retry)
                .map(|msg| Message::Agents(agents::Message::Transcript(msg)))
        } else {
            self.transcript
                .images
                .load(source, retry)
                .map(Message::Transcript)
        }
    }

    fn update_composer(
        &mut self,
        message: composer::Message,
        state: &Backend,
        settings: &Settings,
    ) -> Action {
        let thread = self
            .thread
            .as_ref()
            .and_then(|id| state.workspace.threads.get(id));
        let service = state
            .remote
            .as_ref()
            .map(composer::Service::Remote)
            .or_else(|| state.session.as_ref().map(composer::Service::Local));
        let side_chat = self.right_panel_availability(state).side_chat;
        let context = service.map(|service| composer::Context {
            locale: settings.locale(),
            service,
            catalog: state.providers.as_ref(),
            thread,
            favorites: &settings.favorite_models,
            side_chat,
            follow_up_behavior: settings.preferences.follow_up_behavior,
            slash_skills: settings.preferences.show_skills_in_slash_menu,
            title_model: settings.title_model.as_deref(),
            defaults: composer::Defaults::new(
                &state.workspace,
                self.project.as_ref().map(|project| project.id.as_str()),
            ),
            directory: thread
                .and_then(|thread| thread.metadata.worktree_path.as_deref())
                .or_else(|| self.project.as_ref().map(|project| project.root.as_path())),
        });
        match self.composer.update(message, context) {
            composer::Action::Preview(selection) => {
                Action::Task(self.open_gallery(selection, false))
            }
            composer::Action::SideChat(prompt) => {
                let open = self.update_right_panel(
                    right_panel::Message::Open(Surface::SideChat),
                    state,
                    settings.preferences.appearance,
                );
                if let Some(session) = &state.session {
                    self.right_panel.side_prompt(session, prompt);
                }
                Action::Task(open)
            }
            composer::Action::None => Action::Task(Task::none()),
            composer::Action::Task(task) => Action::Task(task.map(Message::Composer)),
            composer::Action::Submitting(thread, task) => Action::Task(Task::batch([
                self.transcript
                    .follow_latest(&thread)
                    .map(Message::Transcript),
                task.map(Message::Composer),
            ])),
            composer::Action::ToggleFavorite(model) => Action::ToggleFavorite(model),
            composer::Action::Sent(thread) => {
                self.thread = Some(thread);
                self.record_location();
                Action::Task(self.sync_inner(state, false))
            }
        }
    }

    fn sidebar_view<'a>(&'a self, state: &'a Backend, settings: &'a Settings) -> sidebar::View<'a> {
        sidebar::View {
            locale: settings.locale(),
            updates: &settings.desktop_updates,
            jump_enabled: self.can_jump()
                && !settings.is_open()
                && !settings.desktop_updates.confirming(),
            keybindings: &settings.keybindings,
            workspace: &state.workspace,
            project: self.project.as_ref().map(|project| project.id.as_str()),
            thread: self.thread.as_deref(),
            drafts: self.composer.draft_rows(&self.terminal, settings.locale()),
            group_threads: settings.preferences.group_threads,
            project_order: settings.preferences.project_order,
            working_section: settings.preferences.working_section,
            confirm_unpin: settings.preferences.confirm_unpin,
            confirm_archive: settings.preferences.confirm_archive,
            confirm_delete: settings.preferences.confirm_delete,
            environment: state.session.as_ref().map(|session| session.environment()),
            is_remote: state.remote.is_some(),
            auto_settle: settings.preferences.auto_settle_threads,
            branches: &self.thread_actions.branches,
            regenerating: &self.thread_actions.regenerating,
        }
    }

    fn can_jump(&self) -> bool {
        self.sidebar.can_jump()
            && self.right_panel.layout() != right_panel::Layout::Expanded
            && !self.composer.picker_open()
            && matches!(
                self.search,
                search::Search::Closed | search::Search::Find { .. }
            )
            && !self.usage.is_open()
            && self.gallery.is_none()
    }

    pub(super) fn view<'a>(
        &'a self,
        state: &'a Backend,
        settings: &'a Settings,
        viewport: Viewport,
        maximized: bool,
    ) -> Element<'a, Message> {
        let mut preferences = settings.preferences;
        let (appearance, cs) = preferences
            .appearance
            .environment(&state.workspace.themes, settings.system_theme);
        preferences.appearance = appearance;
        let width = viewport.width;
        let project = self.project.as_ref();
        let thread: Option<&Thread> = self
            .thread
            .as_ref()
            .and_then(|id| state.workspace.threads.get(id));
        let brand_width = self.sidebar.expanded_width(width);
        let sidebar_width = self.sidebar.width(width);
        let layout = self.right_panel.layout();
        let right_animating = self.right_panel.is_animating();
        let surfaces = self.right_panel_availability(state);
        let (split_ratio, lower, upper) = self.right_panel.split(width, sidebar_width);
        let active_ratio = self.right_panel.animated_ratio(split_ratio);
        let show_split = layout == right_panel::Layout::Split || right_animating;
        let workspace_width = if show_split {
            (width * active_ratio).max(0.0)
        } else {
            width
        };
        let conversation_width = (workspace_width - sidebar_width).max(0.0);
        let sidebar_visible = sidebar_width > 1.0;
        let left_inset = if sidebar_visible { 0.0 } else { INSET_MARGIN };
        let right_inset = if show_split && layout != right_panel::Layout::Closed {
            4.0
        } else {
            INSET_MARGIN
        };
        let paper_width = (conversation_width - left_inset - right_inset).max(0.0);
        let details_width = details::width(paper_width);
        let typography = preferences.typography;
        let lane_font_size = if thread.is_some() || self.agents.active() {
            typography.input_size().max(typography.chat_size())
        } else {
            typography.input_size()
        };
        let min_chat = (lane_font_size * 36.0).max(440.0);
        let details_fit =
            paper_width >= details_width + DETAILS_GAP + min_chat + transcript::RAIL_WIDTH;
        let details_default = self.details_default(preferences.show_details);
        let show_details = (details_fit && self.current_path().is_some())
            .then(|| self.details.visible(details_default));
        let details_open = show_details.unwrap_or(false);
        let details_progress = if show_details.is_some() {
            self.details.progress(details_default)
        } else {
            0.0
        };
        let (header, body): (Element<'a, Message>, Element<'a, Message>) = if layout
            == right_panel::Layout::Expanded
            && !right_animating
        {
            (
                self.right_header(maximized, surfaces, settings.locale(), cs),
                inset_paper(
                    self.with_bottom_terminal(
                        self.right_surface(state, surfaces, preferences, cs, settings.locale()),
                        preferences.appearance,
                        cs,
                        settings.locale(),
                    ),
                    cs,
                    Padding::ZERO
                        .left(INSET_MARGIN)
                        .right(INSET_MARGIN)
                        .bottom(INSET_MARGIN),
                ),
            )
        } else {
            let sidebar_view = self.sidebar_view(state, settings);
            let sidebar = self
                .sidebar
                .view(&sidebar_view, sidebar_width, cs)
                .map(Message::Sidebar);
            let header_window_controls = layout == right_panel::Layout::Closed;
            let header = self.header(
                (&sidebar_view, brand_width, sidebar_width),
                thread,
                show_details,
                header_window_controls,
                cs,
                maximized,
                paper_width,
            );
            let body = if let Some(picker) = &self.picker {
                picker.view(settings.locale(), cs).map(Message::Picker)
            } else if project.is_some() {
                self.conversation(
                    state,
                    settings,
                    thread,
                    details_open,
                    details_progress,
                    Viewport::new(paper_width, viewport.height),
                )
            } else {
                self.empty(state, settings.locale(), cs)
            };
            let paper = inset_paper(
                body,
                cs,
                Padding::ZERO
                    .left(left_inset)
                    .right(right_inset)
                    .bottom(INSET_MARGIN),
            );
            let left = row![sidebar, paper].width(Fill).height(Fill);
            if show_split {
                let header = if layout == right_panel::Layout::Closed {
                    header
                } else if right_animating {
                    let left_header_width =
                        workspace_width.min((width - RIGHT_HEADER_MIN_WIDTH).max(0.0));
                    let layout_width = (width * split_ratio).max(brand_width);
                    row![
                        motion::clipped_width(left_header_width, layout_width, header)
                            .height(titlebar::HEIGHT)
                            .interactive(layout != right_panel::Layout::Expanded),
                        self.right_header(maximized, surfaces, settings.locale(), cs),
                    ]
                    .width(Fill)
                    .into()
                } else {
                    row![
                        container(header).width(workspace_width),
                        self.right_header(maximized, surfaces, settings.locale(), cs),
                    ]
                    .width(Fill)
                    .into()
                };
                let (min_limit, max_limit) = if right_animating {
                    (lower.min(active_ratio), upper.max(active_ratio))
                } else {
                    (lower, upper)
                };
                let right = inset_paper(
                    self.right_surface(state, surfaces, preferences, cs, settings.locale()),
                    cs,
                    Padding::ZERO
                        .left(4.0)
                        .right(INSET_MARGIN)
                        .bottom(INSET_MARGIN),
                );
                let right = if layout == right_panel::Layout::Closed {
                    motion::inert(false, right).into()
                } else {
                    right
                };
                let left: Element<'a, Message> = if layout == right_panel::Layout::Expanded {
                    motion::inert(false, left).into()
                } else {
                    left.into()
                };
                let body = resizable(left, right)
                    .axis(Axis::Horizontal)
                    .ratio(active_ratio)
                    .limits(min_limit, max_limit)
                    .grip(true)
                    .on_resize(|ratio| Message::RightPanel(right_panel::Message::Resize(ratio)));
                (header, body.into())
            } else {
                (header, left.into())
            }
        };
        let content = style::surface(
            column![
                header,
                column![].push(self.search.find_bar(
                    &self.search_motion,
                    thread,
                    settings.locale(),
                    cs
                )),
                body
            ]
            .width(Fill)
            .height(Fill),
            cs.chrome(),
            0.0,
        )
        .width(Fill)
        .height(Fill);
        let mut layers = Stack::new().push(content);
        if !maximized {
            layers = layers.push(titlebar::resize_border().map(Message::Titlebar));
        }
        let base = self.usage.overlay(
            self.palette(
                layers.into(),
                &state.workspace,
                viewport,
                settings.locale(),
                cs,
                &settings.keybindings,
            ),
            viewport,
            settings.locale(),
            cs,
        );
        let base = settings.overlay(base, viewport, state, cs);
        let markdown = self
            .gallery
            .as_ref()
            .and_then(|g| match &g.selection.current()?.source {
                gallery::Source::Markdown(source) => {
                    let transcript = if g.agent {
                        &self.agents.transcript
                    } else {
                        &self.transcript
                    };
                    transcript.images.get(source)
                }
                _ => None,
            });
        gallery::Gallery::overlay(
            self.gallery.as_ref(),
            self.notifications.overlay(base),
            markdown,
            viewport,
            settings.locale(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn header<'a>(
        &'a self,
        (sidebar_view, brand_width, _sidebar_width): (&sidebar::View<'_>, f32, f32),
        thread: Option<&'a Thread>,
        show_details: Option<bool>,
        window_controls: bool,
        cs: Colors,
        maximized: bool,
        width: f32,
    ) -> Element<'a, Message> {
        let locale = sidebar_view.locale;
        let wt = locale.workbench();
        let brand = self
            .sidebar
            .header(
                self.history.can_go_back(),
                self.history.can_go_forward(),
                locale,
                cs,
            )
            .map(Message::Sidebar);
        let brand = titlebar::drag_region(titlebar::brand(brand, brand_width), Message::Titlebar);

        let project = self.project.as_ref();
        let folder = self
            .current_path()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy());
        let name = folder
            .as_deref()
            .or_else(|| project.map(|project| project.title.as_str()));
        let compact = width < 640.0;
        let mut trail = breadcrumb().separator(lucide::SLASH);
        if let Some(name) = name {
            let label = row![
                style::project_icon(name),
                container(
                    text(sidebar::short(name, if compact { 9 } else { 30 }))
                        .size(TypeScale::UI)
                        .font(style::font_medium(locale))
                        .color(if thread.is_some() { cs.muted } else { cs.text })
                        .wrapping(text::Wrapping::None)
                )
                .max_width(if compact { 72.0 } else { 250.0 })
                .clip(true),
            ]
            .spacing(6)
            .align_y(Center);
            trail = trail.item(
                style::control_with(label, ButtonStyle::Quiet)
                    .size(Size::Xs)
                    .padding_x(5.0)
                    .on_press_maybe(project.map(|_| Message::Sidebar(sidebar::Message::NewThread))),
            );
        }
        if let (Some(thread), Some(project)) = (thread, project) {
            let limit = if compact && self.agents.active() {
                10
            } else if compact {
                24
            } else if self.agents.active() {
                38
            } else {
                60
            };
            trail = trail.item(
                self.sidebar
                    .title_menu(thread, project, sidebar_view, limit, cs)
                    .map(Message::Sidebar),
            );
            trail = self.agents.breadcrumbs(trail, compact, locale, cs);
        }
        let trail = titlebar::drag_region(
            container(container(trail).align_y(Center).height(30).clip(true))
                .align_y(Center)
                .padding([0, 8])
                .width(Fill)
                .height(Fill),
            Message::Titlebar,
        );
        let mut panels = row![].spacing(4).align_y(Center);
        if let Some(show_details) = show_details {
            let (label, variant) = if show_details {
                (wt.hide_thread_details, ButtonStyle::Selected)
            } else {
                (wt.show_thread_details, ButtonStyle::Quiet)
            };
            panels = panels.push(titlebar::panel_button(
                lucide::PANEL_RIGHT,
                label,
                variant,
                Some(Message::Details(details::Message::Toggle)),
            ));
        }
        if window_controls {
            panels = panels
                .push(self.terminal_toggle(locale))
                .push(self.right_panel_toggle(locale));
        }
        style::surface(
            row![
                brand,
                trail,
                panels.padding([0, 10]),
                window_controls.then(|| titlebar::window_buttons(maximized, sidebar_view.locale)
                    .map(Message::Titlebar)),
            ]
            .align_y(Center)
            .height(Fill)
            .width(Fill),
            cs.chrome(),
            0.0,
        )
        .height(titlebar::HEIGHT)
        .width(Fill)
        .into()
    }

    fn terminal_available(&self) -> bool {
        self.picker.is_none() && self.terminal.available()
    }

    fn right_panel_availability(&self, state: &Backend) -> right_panel::Availability {
        let workspace_ready =
            self.picker.is_none() && self.project.is_some() && state.session.is_some();
        let side_chat = self
            .thread
            .as_deref()
            .and_then(|id| state.workspace.threads.get(id))
            .is_some_and(|thread| {
                !thread.is_side_chat()
                    && thread.model.instance_id == "codex"
                    && state
                        .providers
                        .as_ref()
                        .and_then(|catalogs| catalogs.get("codex"))
                        .is_some_and(|catalog| catalog.available)
            });
        right_panel::Availability {
            terminal: self.terminal_available(),
            files: workspace_ready,
            git: workspace_ready && self.right_panel.git_available(),
            side_chat: workspace_ready && side_chat,
        }
    }

    fn terminal_toggle(&self, locale: Locale) -> Element<'static, Message> {
        let wt = locale.workbench();
        let (label, style) = if self.terminal.dock() == Some(terminal::Dock::Bottom) {
            (wt.hide_terminal, ButtonStyle::Selected)
        } else {
            (wt.show_bottom_terminal, ButtonStyle::Quiet)
        };
        titlebar::panel_button(
            lucide::SQUARE_TERMINAL,
            label,
            style,
            self.terminal_available()
                .then_some(Message::Terminal(terminal::Message::Toggle)),
        )
    }

    fn right_panel_toggle(&self, locale: Locale) -> Element<'static, Message> {
        let wt = locale.workbench();
        let (label, style) = if self.right_panel.layout() == right_panel::Layout::Closed {
            (wt.show_right_panel, ButtonStyle::Quiet)
        } else {
            (wt.hide_right_panel, ButtonStyle::Selected)
        };
        container(titlebar::panel_button(
            lucide::COLUMNS_2,
            label,
            style,
            Some(Message::RightPanel(right_panel::Message::Toggle)),
        ))
        .id("right-panel-toggle")
        .into()
    }

    fn right_header(
        &self,
        maximized: bool,
        available: right_panel::Availability,
        locale: Locale,
        cs: Colors,
    ) -> Element<'static, Message> {
        let wt = locale.workbench();
        let expanded = self.right_panel.layout() == right_panel::Layout::Expanded;
        let (expand_icon, expand_label) = if expanded {
            (lucide::MINIMIZE_2, wt.restore_split_view)
        } else {
            (lucide::MAXIMIZE_2, wt.expand_right_panel)
        };
        let panels = row![
            titlebar::panel_button(
                expand_icon,
                expand_label,
                ButtonStyle::Quiet,
                Some(Message::RightPanel(right_panel::Message::Expand)),
            ),
            self.terminal_toggle(locale),
            self.right_panel_toggle(locale),
        ]
        .align_y(Center)
        .spacing(4)
        .padding([0, 10]);
        let filler =
            titlebar::drag_region(Space::new().width(Fill).height(Fill), Message::Titlebar);
        style::surface(
            row![
                container(right_panel::add_button(available, locale).map(Message::RightPanel))
                    .padding([0, 6]),
                filler,
                panels,
                titlebar::window_buttons(maximized, locale).map(Message::Titlebar),
            ]
            .align_y(Center)
            .height(Fill)
            .width(Fill),
            cs.chrome(),
            0.0,
        )
        .height(titlebar::HEIGHT)
        .width(Fill)
        .into()
    }

    fn right_surface<'a>(
        &'a self,
        state: &'a Backend,
        available: right_panel::Availability,
        preferences: settings::Preferences,
        colors: Colors,
        locale: Locale,
    ) -> Element<'a, Message> {
        let appearance = preferences.appearance;
        let active = if self.right_panel.active() == Some(Surface::Terminal)
            && self.terminal.dock() == Some(terminal::Dock::Right)
        {
            self.terminal
                .view(appearance, colors, locale)
                .map(Message::Terminal)
        } else {
            self.right_panel
                .view(
                    &state.workspace,
                    available,
                    locale,
                    colors,
                    preferences.diff_layout,
                )
                .map(Message::RightPanel)
        };
        column![
            self.right_panel
                .tabs(locale, colors)
                .map(|tabs| tabs.map(Message::RightPanel)),
            container(active).width(Fill).height(Fill),
        ]
        .width(Fill)
        .height(Fill)
        .into()
    }

    fn conversation<'a>(
        &'a self,
        state: &'a Backend,
        settings: &'a Settings,
        thread: Option<&'a Thread>,
        details_open: bool,
        details_progress: f32,
        viewport: Viewport,
    ) -> Element<'a, Message> {
        let mut preferences = settings.preferences;
        let (appearance, cs) = preferences
            .appearance
            .environment(&state.workspace.themes, settings.system_theme);
        preferences.appearance = appearance;
        let paper_width = viewport.width;
        let details_width = details::width(paper_width);
        let animated_details = (details_width * details_progress).max(0.0);
        let stage_width = (paper_width - animated_details).max(1.0);
        let viewing_agent = self.agents.active();
        let pending = self.composer.pending().filter(|_| !viewing_agent);
        let project_draft = self.thread.is_none() && pending.is_none() && !viewing_agent;
        let dock_progress = self.draft_dock.progress(project_draft);
        let draft_animating = self.draft_dock.is_animating();
        let exiting_thread = if project_draft && draft_animating {
            self.draft_dock
                .exiting_thread
                .as_deref()
                .and_then(|id| state.workspace.threads.get(id))
        } else {
            None
        };
        let displayed = if viewing_agent {
            self.agents.thread()
        } else {
            thread
                .or_else(|| state.workspace.threads.get(&pending?.thread))
                .or(exiting_thread)
        };
        let transcript_state = if viewing_agent {
            &self.agents.transcript
        } else {
            &self.transcript
        };
        let rail = displayed.filter(|thread| thread.runs.len() > 1);
        let leading = rail.map_or(CONTENT_GUTTER, |_| transcript::RAIL_WIDTH + 3.0);

        let draft_measure = preferences.typography.input_size();
        let draft_max_width = match preferences.chat_width {
            settings::ChatWidth::Comfortable => 48.0 * draft_measure,
            settings::ChatWidth::Wide => 68.0 * draft_measure,
            settings::ChatWidth::Full => f32::INFINITY,
        };
        let draft_lane_width = (stage_width - CONTENT_GUTTER * 2.0).max(1.0);
        let draft_chat_width = draft_lane_width.min(draft_max_width);

        let conv_measure = preferences.typography.chat_size();
        let conv_max_width = match preferences.chat_width {
            settings::ChatWidth::Comfortable => 52.0 * conv_measure,
            settings::ChatWidth::Wide => 68.0 * conv_measure,
            settings::ChatWidth::Full => f32::INFINITY,
        };
        let conv_lane_width = (stage_width - CONTENT_GUTTER - leading).max(1.0);
        let conv_chat_width = conv_lane_width.min(conv_max_width);
        let conv_left = leading + (conv_lane_width - conv_chat_width) / 2.0;

        let composer_width = motion::lerp(draft_chat_width, conv_chat_width, dock_progress);
        let draft_factor = 1.0 - dock_progress;
        let message_column = transcript::MessageColumn {
            left: conv_left,
            width: conv_chat_width,
        };
        let map_transcript = move |message| {
            if viewing_agent {
                Message::Agents(agents::Message::Transcript(message))
            } else {
                Message::Transcript(message)
            }
        };
        let locale = settings.locale();
        let wt = locale.workbench();

        let show_draft = (project_draft || draft_animating)
            && (self.project.is_some() || self.draft_dock.exiting_project.is_some());
        let show_timeline = !project_draft || exiting_thread.is_some();

        let (hero_alpha, hero_offset_y, starters_alpha, starters_offset_y) = if project_draft {
            // Reverse (`1.0 -> 0.0`, + New thread): Hero softly materializes above once
            // exiting messages dissolve; starter cards fade in beneath the rising composer
            // in the final ~45% while preserving full clearance below the composer edge.
            let hero_a = ((0.75 - dock_progress) / 0.75).clamp(0.0, 1.0);
            let starters_a = ((0.45 - dock_progress) / 0.45).clamp(0.0, 1.0);
            (
                hero_a,
                -18.0 * (1.0 - hero_a),
                starters_a,
                14.0 * (1.0 - starters_a),
            )
        } else {
            // Forward (`0.0 -> 1.0`, Send first message): Hero drifts upward & fades out
            // in first ~55%; starter cards sink ahead of the composer & fade out in first ~45%.
            let hero_a = (1.0 - dock_progress / 0.55).clamp(0.0, 1.0);
            let starters_a = (1.0 - dock_progress / 0.45).clamp(0.0, 1.0);
            (
                hero_a,
                -26.0 * dock_progress,
                starters_a,
                18.0 * dock_progress,
            )
        };
        let (timeline_alpha, timeline_offset_y) = if !show_timeline {
            (0.0, 0.0)
        } else if project_draft {
            // Reverse exiting conversation: starts opaque at `t = 1.0` (zero first-frame pop)
            // and gently lifts/dissolves away across `1.0 -> 0.55`.
            let tl_a = ((dock_progress - 0.55) / 0.45).clamp(0.0, 1.0);
            (tl_a, -14.0 * (1.0 - tl_a))
        } else if draft_animating {
            let tl_a = ((dock_progress - 0.25) / 0.75).clamp(0.0, 1.0);
            (tl_a, 12.0 * (1.0 - tl_a))
        } else {
            (1.0, 0.0)
        };

        let composer = self
            .composer
            .view(
                state,
                thread,
                settings,
                composer::Defaults::new(
                    &state.workspace,
                    self.project.as_ref().map(|project| project.id.as_str()),
                ),
                Viewport::new(composer_width, viewport.height),
                draft_factor,
                cs,
            )
            .map(Message::Composer);

        let dock: Element<'a, Message> = if viewing_agent {
            column![
                style::control(wt.back_to_thread, ButtonStyle::Quiet)
                    .on_press(Message::Agents(agents::Message::Open(Vec::new())))
            ]
            .width(Fill)
            .into()
        } else {
            let mut dock = column![composer].spacing(conv_measure * 0.35).width(Fill);
            if !project_draft
                && state.remote.is_some()
                && let Some(thread) = thread
                && !thread.subagents.is_empty()
            {
                let mut children = row![].spacing(4);
                for child in &thread.subagents {
                    children = children.push(
                        style::control(
                            child.title.as_deref().unwrap_or(&child.id),
                            ButtonStyle::Quiet,
                        )
                        .on_press(Message::Agents(agents::Message::Open(
                            agents::path_to(&child.id, &thread.subagents),
                        ))),
                    );
                }
                dock = dock.push(children.wrap());
            }
            dock.into()
        };

        let draft_project = if project_draft {
            self.project.as_ref()
        } else {
            self.draft_dock
                .exiting_project
                .as_ref()
                .or(self.project.as_ref())
        };
        let (hero, starters): (Element<'a, Message>, Element<'a, Message>) =
            if show_draft && let Some(project) = draft_project {
                let hero_cs = cs.with_alpha(hero_alpha);
                let emblem = brand::draft_emblem(hero_cs);
                let heading = sidebar::draft_heading(
                    project,
                    &state.workspace,
                    preferences.project_order,
                    draft_chat_width,
                    preferences.typography.input_size(),
                    locale,
                    hero_cs,
                )
                .map(Message::Sidebar);

                let path_text = project.root.to_string_lossy();
                let mut meta = row![
                    lucide::FOLDER.sized(13).color(hero_cs.muted),
                    text(sidebar::short(&path_text, 40))
                        .size(TypeScale::CAPTION)
                        .font(shadcn_iced::font::mono())
                        .color(hero_cs.muted),
                ]
                .spacing(6)
                .align_y(Center);
                if let Some(branch) = self.details.branch() {
                    meta = meta
                        .push(text("·").size(TypeScale::CAPTION).color(hero_cs.faint))
                        .push(lucide::GIT_BRANCH.sized(13).color(hero_cs.muted))
                        .push(
                            text(sidebar::short(branch, 22))
                                .size(TypeScale::CAPTION)
                                .font(shadcn_iced::font::mono())
                                .color(hero_cs.muted),
                        );
                }
                meta = meta
                    .push(text("·").size(TypeScale::CAPTION).color(hero_cs.faint))
                    .push(
                        text(if state.remote.is_some() {
                            wt.remote_workspace_ready
                        } else {
                            wt.local_workspace_ready
                        })
                        .size(TypeScale::CAPTION)
                        .font(style::font_ui(locale))
                        .color(hero_cs.muted),
                    );

                let hero_view = column![
                    emblem,
                    container(heading).padding(Padding::ZERO.top(14.0)),
                    container(meta).padding(Padding::ZERO.top(8.0).bottom(22.0)),
                ]
                .align_x(Center)
                .width(Fill)
                .into();

                let show_starters = draft_chat_width >= 440.0 && viewport.height >= 500.0;
                let starters_view = if show_starters {
                    let starters_cs = cs.with_alpha(starters_alpha);
                    container(draft_starters(&project.title, locale, starters_cs))
                        .padding(Padding::ZERO.top(14.0))
                        .width(Fill)
                        .into()
                } else {
                    Space::new().into()
                };
                (hero_view, starters_view)
            } else {
                (Space::new().into(), Space::new().into())
            };

        let timeline: Element<'a, Message> = if show_timeline {
            let timeline_cs = cs.with_alpha(timeline_alpha);
            let transcript = if viewing_agent && displayed.is_none() {
                message_column
                    .place(
                        self.agents
                            .view_loading(locale, timeline_cs)
                            .map(Message::Agents),
                    )
                    .height(Fill)
                    .into()
            } else {
                let fork = match displayed {
                    Some(thread)
                        if !viewing_agent && !thread.is_side_chat() && state.session.is_some() =>
                    {
                        if self.thread_actions.forking.contains(&thread.id) {
                            transcript::ForkButton::Pending
                        } else {
                            transcript::ForkButton::Ready
                        }
                    }
                    _ => transcript::ForkButton::Hidden,
                };
                transcript_state
                    .view(
                        transcript::Conversation {
                            thread: displayed,
                            pending,
                        },
                        state.session.as_ref(),
                        locale,
                        timeline_cs,
                        preferences,
                        message_column,
                        fork,
                    )
                    .map(map_transcript)
            };
            let mut timeline = Stack::new().push(transcript);
            if let Some(thread) = rail {
                timeline = timeline.push(
                    transcript_state
                        .rail(thread, locale, timeline_cs)
                        .map(map_transcript),
                );
            }
            container(timeline).width(Fill).height(Fill).into()
        } else {
            Space::new().into()
        };

        let main_stage: Element<'a, Message> = motion::draft_dock_stage(
            motion::DraftDockConfig {
                progress: dock_progress,
                is_draft: project_draft,
                gutter: CONTENT_GUTTER,
                draft_width: draft_chat_width,
                dock_width: conv_chat_width,
                dock_left: conv_left,
                dock_top_pad: DOCK_TOP_PAD,
                dock_bottom_pad: DOCK_BOTTOM_PAD,
                show_draft,
                show_timeline,
                hero_alpha,
                hero_offset_y,
                hero_interactive: project_draft && hero_alpha > 0.5,
                starters_alpha,
                starters_offset_y,
                starters_interactive: project_draft && starters_alpha > 0.5,
                timeline_alpha,
                timeline_offset_y,
                timeline_interactive: !project_draft && timeline_alpha > 0.5,
            },
            dock,
            timeline,
            hero,
            starters,
        )
        .into();

        let mut workspace_row = row![main_stage].width(Fill).height(Fill);
        if details_open || details_progress > 0.001 {
            let details_cs = cs.with_alpha(details_progress);
            let right = self
                .details
                .view(
                    state.session.as_ref().map(|session| session.environment()),
                    state.remote.is_some(),
                    thread,
                    details_width,
                    locale,
                    details_cs,
                )
                .map(Message::Details);
            workspace_row = workspace_row.push(
                motion::clipped_width(animated_details, details_width, right)
                    .height(Fill)
                    .interactive(details_open),
            );
        }
        self.with_bottom_terminal(workspace_row.into(), preferences.appearance, cs, locale)
    }

    fn with_bottom_terminal<'a>(
        &'a self,
        content: Element<'a, Message>,
        appearance: Appearance,
        cs: Colors,
        locale: Locale,
    ) -> Element<'a, Message> {
        if self.terminal.bottom_visible() {
            let animating = self.terminal.is_animating();
            let ratio = self.terminal.animated_split();
            let (min_limit, max_limit) = if animating {
                (
                    terminal::MIN_SPLIT.min(ratio),
                    terminal::MAX_SPLIT.max(ratio),
                )
            } else {
                (terminal::MIN_SPLIT, terminal::MAX_SPLIT)
            };
            let pane = self
                .terminal
                .view(appearance, cs, locale)
                .map(Message::Terminal);
            let pane = if self.terminal.dock() == Some(terminal::Dock::Bottom) {
                pane
            } else {
                motion::inert(false, pane).into()
            };
            resizable(content, pane)
                .axis(Axis::Vertical)
                .ratio(ratio)
                .limits(min_limit, max_limit)
                .grip(true)
                .on_resize(|ratio| Message::Terminal(terminal::Message::Split(ratio)))
                .into()
        } else {
            content
        }
    }

    fn empty<'a>(&'a self, state: &'a Backend, locale: Locale, cs: Colors) -> Element<'a, Message> {
        let wt = locale.workbench();
        let emblem = brand::draft_emblem(cs);
        let mut hero = column![
            emblem,
            text(wt.open_workspace)
                .size(TypeScale::TITLE)
                .font(style::font_heading(locale))
                .color(cs.text),
        ]
        .align_x(Center)
        .spacing(12);
        if let Some(error) = self.error.as_deref().or(state.error.as_deref()) {
            hero = hero.push(
                style::bordered_surface(
                    row![
                        lucide::CIRCLE_ALERT.sized(14).color(cs.danger),
                        text(error)
                            .size(TypeScale::UI)
                            .font(style::font_ui(locale))
                            .color(cs.danger),
                    ]
                    .spacing(8)
                    .align_y(Center),
                    cs.danger.scale_alpha(0.08),
                    cs.danger.scale_alpha(0.24),
                    Radius::MD,
                )
                .padding([8, 12]),
            );
            if state.error.is_some() {
                hero = hero.push(
                    style::control(locale.common().retry, ButtonStyle::Primary)
                        .on_press(Message::Retry),
                );
            }
        } else if self.requested.is_some() {
            hero = hero.push(
                text(wt.opening_workspace)
                    .size(TypeScale::UI)
                    .font(style::font_ui(locale))
                    .color(cs.muted),
            );
        } else {
            let cta = style::control_with(
                row![
                    lucide::FOLDER_PLUS.sized(14),
                    text(wt.add_project)
                        .size(TypeScale::UI)
                        .font(style::font_medium(locale)),
                ]
                .spacing(7)
                .align_y(Center),
                ButtonStyle::Primary,
            )
            .padding_x(16.0)
            .on_press(Message::Sidebar(sidebar::Message::OpenFolder));
            let shortcuts = row![
                row![
                    kbd("Ctrl+O"),
                    text(wt.add_project)
                        .size(TypeScale::CAPTION)
                        .font(style::font_ui(locale))
                        .color(cs.faint),
                ]
                .spacing(5)
                .align_y(Center),
                style::hairline_v(cs.border_subtle, 12.0),
                row![
                    kbd("Ctrl+K"),
                    text(locale.panels().palette_group_actions)
                        .size(TypeScale::CAPTION)
                        .font(style::font_ui(locale))
                        .color(cs.faint),
                ]
                .spacing(5)
                .align_y(Center),
            ]
            .spacing(12)
            .align_y(Center);
            hero = hero
                .push(container(cta).padding(Padding::ZERO.top(4.0)))
                .push(container(shortcuts).padding(Padding::ZERO.top(6.0)));
        }
        container(container(hero).max_width(440).padding([24, 28]))
            .center(Fill)
            .into()
    }
}

fn inset_paper<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    cs: Colors,
    padding: Padding,
) -> Element<'a, M> {
    container(
        style::bordered_surface(content, cs.canvas(), cs.border_subtle, Radius::LG)
            .width(Fill)
            .height(Fill)
            .clip(true),
    )
    .padding(padding)
    .width(Fill)
    .height(Fill)
    .into()
}

fn draft_starters(project_title: &str, locale: Locale, cs: Colors) -> Element<'static, Message> {
    let prompts = locale.draft_starter_prompts(project_title);
    let specs: [(Icon, iced::Color); 3] = [
        (lucide::COMPASS, cs.accent),
        (lucide::SEARCH, cs.warning),
        (lucide::PLUS, cs.success),
    ];
    let mut cards = row![].spacing(8).width(Fill);
    for ((title, desc, prompt), (icon, tone)) in prompts.into_iter().zip(specs) {
        let body = column![
            row![
                icon.sized(14).color(tone),
                text(title)
                    .size(TypeScale::UI)
                    .font(style::font_medium(locale))
                    .color(cs.text)
                    .wrapping(text::Wrapping::None),
            ]
            .spacing(6)
            .align_y(Center),
            container(
                text(desc)
                    .size(TypeScale::CAPTION)
                    .font(style::font_ui(locale))
                    .color(cs.muted)
                    .wrapping(text::Wrapping::None),
            )
            .width(Fill)
            .clip(true),
        ]
        .spacing(4)
        .width(Fill);
        let card = Pressable::new(body)
            .width(Fill)
            .padding([10, 12])
            .focusable(true)
            .on_press(Message::Composer(composer::Message::ApplyStarter(prompt)))
            .style(move |_, status| {
                let (background, stroke, shadow) = match status {
                    button::Status::Hovered => (
                        cs.surface,
                        cs.border,
                        style::shadow(ShadowLevel::Subtle, cs.dark),
                    ),
                    button::Status::Pressed => (cs.hover, cs.border_strong, Default::default()),
                    _ => (cs.surface_subtle, cs.border_subtle, Default::default()),
                };
                button::Style {
                    background: Some(background.into()),
                    text_color: cs.text,
                    border: border::rounded(10.0).width(1.0).color(stroke),
                    shadow,
                    snap: true,
                }
            });
        cards = cards.push(card);
    }
    cards.into()
}

fn conversation_directory<'a>(
    project: Option<&'a Project>,
    thread: Option<&'a Thread>,
) -> Option<&'a Path> {
    thread
        .and_then(|thread| thread.metadata.worktree_path.as_deref())
        .or_else(|| project.map(|project| project.root.as_path()))
}
