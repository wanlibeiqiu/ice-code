use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

use ice_ui::{
    dropdown_menu,
    menu::{item, menu},
};
use iced::{
    Center, Element, Fill, Padding, border,
    widget::{Column, Space, button as iced_button, column, container, row, text},
};
use shadcn_iced::{
    avatar::{Size as AvatarSize, avatar, avatar_group},
    button::Size,
    icon::lucide,
    primitive::{Align, Pressable},
    tooltip::tooltip,
};
use t3coder_core::orchestration::{Project, Thread, ThreadSection, Workspace};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use super::{Message, Sidebar, View, menu, short, thread_row};
use crate::app::{
    i18n::Locale,
    motion,
    settings::ProjectOrder,
    style::{self, ButtonStyle, Colors, Radius, TypeScale},
};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Section {
    Pinned,
    Active,
    Working,
    Settled,
    Snoozed,
    Archived,
}

impl Section {
    fn spring_index(self) -> Option<usize> {
        match self {
            Self::Pinned => None,
            Self::Active => Some(super::SECTION_ACTIVE),
            Self::Working => Some(super::SECTION_WORKING),
            Self::Settled => Some(super::SECTION_SETTLED),
            Self::Snoozed => Some(super::SECTION_SNOOZED),
            Self::Archived => Some(super::SECTION_ARCHIVED),
        }
    }
}

enum SectionRow<'a> {
    Project(&'a Project),
    Thread(Entry<'a>),
}

enum Row<'a, 'v> {
    Filter(&'a Project),
    Project(&'a Project),
    Heading(&'static str, usize, bool, Option<Message>),
    Section {
        section: Section,
        label: &'static str,
        count: usize,
        expanded: bool,
        toggle: Option<Message>,
        rows: Vec<SectionRow<'a>>,
    },
    WorkingSection {
        label: &'static str,
        count: usize,
        expanded: bool,
        summary_projects: Vec<&'a Project>,
        rows: Vec<SectionRow<'a>>,
    },
    Draft(&'a Project, &'v super::DraftRow<'a>),
    Empty(&'static str),
}

pub(super) struct Entry<'a> {
    pub(super) thread: &'a Thread,
    pub(super) project: &'a Project,
    activity: OffsetDateTime,
    pub(super) hit: Option<super::super::search::Hit>,
}

impl Entry<'_> {
    pub(super) fn target(&self) -> Message {
        match &self.hit {
            Some(hit) => Message::Match(self.thread.id.clone(), hit.message.clone()),
            None => Message::Thread(self.thread.id.clone()),
        }
    }
}

impl Sidebar {
    fn section_progress_for(&self, section: Section, expanded: bool) -> f32 {
        match section.spring_index() {
            Some(index) => self.section_progress(index, expanded),
            None => {
                if expanded {
                    1.0
                } else {
                    0.0
                }
            }
        }
    }

    pub(in crate::app::workbench) fn message_hit(
        &self,
        thread: &Thread,
        query: &str,
    ) -> Option<super::super::search::Hit> {
        if query.is_empty() || query.starts_with("ice-thread://") {
            return None;
        }
        super::super::search::matches(thread, query)
            .next_back()
            .or_else(|| self.remote_hits.get(&thread.id).cloned())
    }

    fn rows<'a, 'v>(&self, view: &'v View<'a>, now: OffsetDateTime) -> Vec<Row<'a, 'v>> {
        let query = self.search.trim();
        let text_query = query.to_lowercase();
        let reference = query.starts_with("ice-thread://");
        let matches =
            |value: &str| text_query.is_empty() || value.to_lowercase().contains(&text_query);
        let project_matches = |project: &Project| {
            !reference
                && (matches(&project.title)
                    || project
                        .root
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(matches))
        };
        let filter = self
            .filter
            .as_deref()
            .and_then(|id| view.workspace.projects.get(id));
        let mut entries = BTreeMap::<Section, Vec<Entry<'a>>>::new();
        for thread in view.workspace.threads.values() {
            if thread.is_side_chat() {
                continue;
            }
            let Some(project) = view.workspace.projects.get(&thread.project_id) else {
                continue;
            };
            let hit =
                (!reference && !text_query.is_empty() && filter.is_none_or(|p| p.id == project.id))
                    .then(|| self.message_hit(thread, &text_query))
                    .flatten();
            let found = if reference {
                view.environment
                    .is_some_and(|env| env.thread_reference(&thread.id) == query)
            } else {
                filter.is_none_or(|filtered| filtered.id == project.id)
                    && (hit.is_some() || matches(&thread.title) || project_matches(project))
            };
            if found {
                let section = thread.section(now, view.auto_settle);
                let section = match section {
                    ThreadSection::Pinned => Section::Pinned,
                    ThreadSection::Active
                        if view.working_section
                            && thread.runs.last().is_some_and(|run| run.status.is_active()) =>
                    {
                        Section::Working
                    }
                    ThreadSection::Active => Section::Active,
                    ThreadSection::Settled => Section::Settled,
                    ThreadSection::Snoozed => Section::Snoozed,
                    ThreadSection::Archived => Section::Archived,
                };
                entries.entry(section).or_default().push(Entry {
                    thread,
                    project,
                    activity: thread.activity_at(now),
                    hit,
                });
            }
        }
        let mut drafts: Vec<_> = view
            .drafts
            .iter()
            .filter_map(|draft| {
                let project = view.workspace.projects.get(draft.project)?;
                (!reference
                    && !view.workspace.threads.contains_key(draft.id)
                    && filter.is_none_or(|filtered| filtered.id == project.id)
                    && (matches(&draft.preview) || project_matches(project)))
                .then_some((project, draft))
            })
            .collect();
        drafts.sort_by_key(|(project, draft)| (!draft.active, &project.title, &project.id));
        let projects_with_threads: BTreeSet<_> = entries
            .values()
            .flatten()
            .map(|entry| entry.project.id.as_str())
            .chain(drafts.iter().map(|(project, _)| project.id.as_str()))
            .collect();
        let has_threads = !projects_with_threads.is_empty();
        let show_projects = !has_threads && !query.is_empty() && !reference;
        let projects = ordered_projects(view.workspace, view.project_order, now, None);
        let mut rows = Vec::new();
        if let Some(project) = filter {
            rows.push(Row::Filter(project));
        }
        if show_projects {
            for &project in &projects {
                if project_matches(project) || projects_with_threads.contains(project.id.as_str()) {
                    rows.push(Row::Project(project));
                }
            }
        }
        let wt = view.locale.workbench();
        if !drafts.is_empty() {
            rows.push(Row::Heading(wt.section_drafts, drafts.len(), true, None));
            rows.extend(
                drafts
                    .into_iter()
                    .map(|(project, draft)| Row::Draft(project, draft)),
            );
        }
        for (section, mut entries) in entries {
            let (label, expanded, toggle) = match section {
                Section::Pinned => (wt.section_pinned, true, None),
                Section::Active => (wt.section_active, self.active, Some(Message::ToggleActive)),
                Section::Working => (
                    wt.section_working,
                    self.working,
                    Some(Message::ToggleWorking),
                ),
                Section::Settled => (
                    wt.section_settled,
                    self.settled || !query.is_empty(),
                    Some(Message::ToggleSettled),
                ),
                Section::Snoozed => (
                    wt.section_snoozed,
                    self.snoozed || !query.is_empty(),
                    Some(Message::ToggleSnoozed),
                ),
                Section::Archived => (
                    wt.section_archived,
                    self.archived || !query.is_empty(),
                    Some(Message::ToggleArchived),
                ),
            };
            let progress = self.section_progress_for(section, expanded);
            let include_rows = expanded || progress > super::MOTION_EPSILON;
            if section == Section::Working {
                entries.sort_by_cached_key(|entry| {
                    Reverse(
                        entry.thread.runs.last().and_then(|run| {
                            OffsetDateTime::parse(&run.requested_at, &Rfc3339).ok()
                        }),
                    )
                });
                let count = entries.len();
                let summary_projects = entries.iter().take(3).map(|entry| entry.project).collect();
                let section_rows = if include_rows {
                    entries.into_iter().map(SectionRow::Thread).collect()
                } else {
                    Vec::new()
                };
                rows.push(Row::WorkingSection {
                    label,
                    count,
                    expanded,
                    summary_projects,
                    rows: section_rows,
                });
                continue;
            }
            let count = entries.len();
            let mut section_rows = Vec::new();
            if include_rows {
                if section == Section::Pinned {
                    entries.sort_by_cached_key(|entry| {
                        let pinned = entry
                            .thread
                            .metadata
                            .pinned_at
                            .as_deref()
                            .and_then(|stamp| OffsetDateTime::parse(stamp, &Rfc3339).ok());
                        (Reverse(pinned), Reverse(entry.activity))
                    });
                } else {
                    entries.sort_by_key(|entry| Reverse(entry.activity));
                }
                if view.group_threads && section == Section::Active && !reference {
                    // Project headings follow consecutive rows so Active stays sorted by activity.
                    let mut previous = None;
                    for entry in entries {
                        if previous != Some(&entry.project.id) {
                            section_rows.push(SectionRow::Project(entry.project));
                            previous = Some(&entry.project.id);
                        }
                        section_rows.push(SectionRow::Thread(entry));
                    }
                } else if view.group_threads && section != Section::Pinned && !reference {
                    let mut grouped = BTreeMap::<&str, Vec<Entry<'a>>>::new();
                    for entry in entries {
                        grouped
                            .entry(entry.project.id.as_str())
                            .or_default()
                            .push(entry);
                    }
                    for &project in &projects {
                        if let Some(group) = grouped.remove(project.id.as_str()) {
                            section_rows.push(SectionRow::Project(project));
                            section_rows.extend(group.into_iter().map(SectionRow::Thread));
                        }
                    }
                } else {
                    section_rows.extend(entries.into_iter().map(SectionRow::Thread));
                }
            }
            rows.push(Row::Section {
                section,
                label,
                count,
                expanded,
                toggle,
                rows: section_rows,
            });
        }
        let empty = if view.workspace.projects.is_empty() {
            Some(wt.empty_add_project)
        } else if !has_threads
            && !query.is_empty()
            && !projects.iter().any(|project| project_matches(project))
        {
            Some(wt.empty_no_matching_threads)
        } else if !has_threads && query.is_empty() && filter.is_some() {
            Some(wt.empty_no_project_threads)
        } else {
            None
        };
        if let Some(label) = empty {
            rows.push(Row::Empty(label));
        }
        rows
    }

    pub(in crate::app::workbench) fn jump(&self, index: u8, view: &View<'_>) -> Option<Message> {
        let mut remaining = usize::from(index);
        for row in self.rows(view, OffsetDateTime::now_utc()) {
            match row {
                Row::Draft(project, _) => {
                    if remaining == 0 {
                        return Some(Message::Project(project.id.clone()));
                    }
                    remaining -= 1;
                }
                Row::Section {
                    expanded: true,
                    rows,
                    ..
                }
                | Row::WorkingSection {
                    expanded: true,
                    rows,
                    ..
                } => {
                    for item in rows {
                        if let SectionRow::Thread(entry) = item {
                            if remaining == 0 {
                                return Some(entry.target());
                            }
                            remaining -= 1;
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }

    pub(super) fn list<'a>(
        &self,
        view: &View<'a>,
        now: OffsetDateTime,
        cs: Colors,
    ) -> Column<'a, Message> {
        let show_hints = view.jump_enabled && self.jump_hint_at.is_some_and(|at| now >= at);
        let mut slot = 0;
        let mut next_hint = || {
            slot += 1;
            show_hints
                .then(|| view.keybindings.jump_label(slot))
                .flatten()
        };
        let mut list = Column::new().width(Fill).spacing(3);
        for row in self.rows(view, now) {
            match row {
                Row::Filter(project) => {
                    list = list.push(
                        style::control_with(
                            row![
                                text(view.locale.filtered_by(&short(&project.title, 20))).size(12),
                                Space::new().width(Fill),
                                lucide::X.sized(13)
                            ]
                            .align_y(Center)
                            .spacing(5),
                            ButtonStyle::Selected,
                        )
                        .size(Size::Sm)
                        .width(Fill)
                        .on_press(Message::ClearProjectFilter),
                    );
                }
                Row::Heading(label, count, expanded, toggle) => {
                    list = list.push(heading(label, count, expanded, toggle, view.locale, cs));
                }
                Row::Section {
                    section,
                    label,
                    count,
                    expanded,
                    toggle,
                    rows,
                } => {
                    let header = heading(label, count, expanded, toggle, view.locale, cs);
                    if section == Section::Pinned {
                        list = list.push(header);
                        for item in rows {
                            list = list.push(match item {
                                SectionRow::Project(project) => project_row(project, view),
                                SectionRow::Thread(entry) => {
                                    self.thread(&entry, view, now, next_hint(), cs)
                                }
                            });
                        }
                        continue;
                    }
                    let progress = self.section_progress_for(section, expanded);
                    if (!expanded && progress <= super::MOTION_EPSILON) || rows.is_empty() {
                        list = list.push(header);
                        continue;
                    }
                    let mut body = Column::new().width(Fill).spacing(3);
                    for item in rows {
                        let element = match item {
                            SectionRow::Project(project) => project_row(project, view),
                            SectionRow::Thread(entry) => {
                                let hint = if expanded { next_hint() } else { None };
                                self.thread(&entry, view, now, hint, cs)
                            }
                        };
                        body = body.push(element);
                    }
                    list = list.push(
                        column![
                            header,
                            motion::collapse(
                                progress,
                                expanded,
                                container(body).padding(Padding::ZERO.top(3)).width(Fill),
                            )
                            .fade(true),
                        ]
                        .width(Fill),
                    );
                }
                Row::WorkingSection {
                    label,
                    count,
                    expanded,
                    summary_projects,
                    rows,
                } => {
                    let progress = self.section_progress_for(Section::Working, expanded);
                    let show_summary = !expanded || progress < 1.0 - super::MOTION_EPSILON;
                    let show_expanded = expanded || progress > super::MOTION_EPSILON;
                    let mut block = Column::new().width(Fill);
                    if show_summary {
                        let summary = working_summary(count, summary_projects, view.locale, cs);
                        if show_expanded {
                            block = block.push(
                                motion::collapse(1.0 - progress, !expanded, summary).fade(true),
                            );
                        } else {
                            block = block.push(summary);
                        }
                    }
                    if show_expanded {
                        let mut body = Column::new().width(Fill).spacing(3);
                        for item in rows {
                            let element = match item {
                                SectionRow::Project(project) => project_row(project, view),
                                SectionRow::Thread(entry) => {
                                    let hint = if expanded { next_hint() } else { None };
                                    self.thread(&entry, view, now, hint, cs)
                                }
                            };
                            body = body.push(element);
                        }
                        let expanded_group = column![
                            heading(
                                label,
                                count,
                                expanded,
                                Some(Message::ToggleWorking),
                                view.locale,
                                cs
                            ),
                            container(body).padding(Padding::ZERO.top(3)).width(Fill),
                        ]
                        .width(Fill);
                        if show_summary {
                            block = block.push(
                                motion::collapse(progress, expanded, expanded_group).fade(true),
                            );
                        } else {
                            block = block.push(expanded_group);
                        }
                    }
                    list = list.push(block);
                }
                Row::Project(project) => {
                    list = list.push(project_row(project, view));
                }
                Row::Draft(project, draft) => {
                    let open = self.menu_is_open(draft.id, menu::Origin::Sidebar);
                    let actions = open.then(|| {
                        let branch = view.branches.get(&project.id).and_then(Option::as_deref);
                        menu::draft_actions(draft, project, branch, view.locale)
                    });
                    let row = thread_row::draft(draft, project, open, next_hint(), view.locale, cs);
                    list = list.push(menu::anchor(row, draft.id, &project.id, actions));
                }
                Row::Empty(label) => {
                    let badge = style::bordered_surface(
                        lucide::MESSAGE_SQUARE_DASHED.sized(16).color(cs.faint),
                        cs.surface_subtle,
                        cs.border_subtle,
                        Radius::PILL,
                    )
                    .center(34);
                    list = list.push(
                        container(
                            column![
                                badge,
                                text(label)
                                    .size(TypeScale::CAPTION)
                                    .font(style::font_ui(view.locale))
                                    .color(cs.muted)
                                    .align_x(Center),
                            ]
                            .spacing(10)
                            .align_x(Center),
                        )
                        .center_x(Fill)
                        .padding([28, 16]),
                    );
                }
            }
        }
        list
    }

    fn thread<'a>(
        &self,
        entry: &Entry<'a>,
        view: &View<'a>,
        now: OffsetDateTime,
        hint: Option<String>,
        cs: Colors,
    ) -> Element<'a, Message> {
        let Entry {
            thread, project, ..
        } = *entry;
        let open = self.menu_is_open(&thread.id, menu::Origin::Sidebar);
        let actions =
            open.then(|| menu::actions(thread, project, view, self.filter.as_deref(), now));
        let row = thread_row::view(entry, view, now, open, hint, cs);
        menu::anchor(row, &thread.id, &project.id, actions)
    }
}

pub(in crate::app::workbench) fn draft_heading(
    project: &Project,
    workspace: &Workspace,
    order: ProjectOrder,
    width: f32,
    input_size: f32,
    locale: Locale,
    cs: Colors,
) -> Element<'static, Message> {
    let wt = locale.workbench();
    let heading_size = (input_size * 1.85).clamp(22.0, 30.0);
    let inline = width >= heading_size * 18.0;
    let name_width = (width - if inline { heading_size * 10.5 } else { 56.0 }).max(96.0);
    let title = short(&project.title, if inline { 24 } else { 32 });
    let heading_font = style::font_heading(locale);
    let name = container(
        text(title)
            .size(if inline {
                (heading_size - 2.0).max(18.0)
            } else {
                (input_size + 2.0).clamp(14.0, 20.0)
            })
            .font(heading_font)
            .color(cs.text)
            .wrapping(text::Wrapping::None),
    )
    .max_width(name_width)
    .clip(true);
    let pill = Pressable::new(
        row![
            style::project_icon_sized(&project.title, if inline { 22.0 } else { 18.0 }),
            name,
            lucide::CHEVRON_DOWN.sized(14).color(cs.muted),
        ]
        .align_y(Center)
        .spacing(7),
    )
    .padding(Padding {
        top: 4.0,
        right: 10.0,
        bottom: 4.0,
        left: 8.0,
    })
    .style(move |_theme, status| {
        let (background, stroke) = match status {
            iced_button::Status::Hovered => {
                (if cs.dark { cs.elevated } else { cs.surface }, cs.border)
            }
            iced_button::Status::Pressed => (cs.selected, cs.accent.scale_alpha(0.35)),
            _ => (cs.surface_subtle, cs.border_subtle),
        };
        iced_button::Style {
            background: Some(background.into()),
            text_color: cs.text,
            border: border::rounded(Radius::MD).width(1).color(stroke),
            ..Default::default()
        }
    });
    let mut choices = menu().width(252.0);
    for candidate in ordered_projects(workspace, order, OffsetDateTime::now_utc(), None) {
        choices = choices.radio(
            short(&candidate.title, 28),
            candidate.id == project.id,
            Message::Project(candidate.id.clone()),
        );
    }
    let choices = choices.separator().item(
        item(wt.add_project)
            .icon(lucide::FOLDER_PLUS)
            .on_select(Message::OpenFolder),
    );
    let picker = dropdown_menu(tooltip(pill, project.title.clone()), choices).align(Align::Center);
    if inline {
        let suffix = if wt.draft_heading_suffix.is_empty() {
            "?"
        } else {
            wt.draft_heading_suffix
        };
        row![
            text(wt.draft_heading_prefix)
                .size(heading_size)
                .font(heading_font)
                .color(cs.text),
            picker,
            text(suffix)
                .size(heading_size)
                .font(heading_font)
                .color(cs.text),
        ]
        .spacing(8)
        .align_y(Center)
        .into()
    } else {
        column![
            text(wt.draft_heading_stacked)
                .size(heading_size)
                .font(heading_font)
                .color(cs.text)
                .align_x(Center),
            picker,
        ]
        .spacing(8)
        .align_x(Center)
        .into()
    }
}

pub(in crate::app::workbench) fn recent_project<'a>(
    workspace: &'a Workspace,
    now: OffsetDateTime,
    leaving: Option<&str>,
) -> Option<&'a Project> {
    ordered_projects(workspace, ProjectOrder::RecentActivity, now, leaving)
        .into_iter()
        .next()
}

pub(super) fn ordered_projects<'a>(
    workspace: &'a Workspace,
    order: ProjectOrder,
    now: OffsetDateTime,
    leaving: Option<&str>,
) -> Vec<&'a Project> {
    let mut projects = workspace.projects.values().collect::<Vec<_>>();
    match order {
        ProjectOrder::Name => projects.sort_by_cached_key(|project| project.title.to_lowercase()),
        ProjectOrder::RecentActivity => {
            let mut activity = BTreeMap::<&str, OffsetDateTime>::new();
            for thread in workspace.threads.values().filter(|thread| {
                !thread.is_side_chat()
                    && leaving != Some(thread.id.as_str())
                    && thread.metadata.archived_at.is_none()
            }) {
                let recent = thread.activity_at(now);
                let last = activity.entry(&thread.project_id).or_insert(recent);
                *last = (*last).max(recent);
            }
            projects.sort_by_cached_key(|project| {
                Reverse(
                    activity
                        .get(project.id.as_str())
                        .copied()
                        .or_else(|| OffsetDateTime::parse(&project.updated_at, &Rfc3339).ok()),
                )
            });
        }
    }
    projects
}

pub(super) fn project_row<'a>(project: &'a Project, view: &View<'a>) -> Element<'a, Message> {
    let selected = view.project == Some(project.id.as_str())
        && view.thread.is_none()
        && !view.drafts.iter().any(|draft| draft.active);
    let name = text(short(&project.title, 26))
        .size(TypeScale::UI)
        .font(if selected {
            style::font_medium(view.locale)
        } else {
            style::font_ui(view.locale)
        });
    style::control_with(
        row![style::project_icon_sized(&project.title, 18.0), name]
            .align_y(Center)
            .spacing(7)
            .width(Fill),
        if selected {
            ButtonStyle::Selected
        } else {
            ButtonStyle::Plain
        },
    )
    .width(Fill)
    .size(Size::Sm)
    .padding_x(7.0)
    .on_press(Message::Project(project.id.clone()))
    .into()
}

fn working_summary(
    count: usize,
    projects: Vec<&Project>,
    locale: Locale,
    cs: Colors,
) -> Element<'static, Message> {
    let avatars = avatar_group(projects.into_iter().map(|project| {
        avatar(
            project
                .title
                .chars()
                .find(|c| c.is_alphanumeric())
                .unwrap_or('•')
                .to_uppercase()
                .to_string(),
        )
        .size(AvatarSize::Sm)
        .diameter(20.0)
    }));
    style::control_with(
        row![
            avatars,
            text(locale.working_count(count)).size(12).color(cs.muted),
            Space::new().width(Fill),
            lucide::CHEVRON_RIGHT.sized(12).color(cs.muted)
        ]
        .spacing(6)
        .align_y(Center),
        ButtonStyle::Quiet,
    )
    .width(Fill)
    .size(Size::Sm)
    .padding_x(7.0)
    .on_press(Message::ToggleWorking)
    .into()
}

fn heading<'a>(
    label: &'static str,
    count: usize,
    expanded: bool,
    toggle: Option<Message>,
    locale: Locale,
    cs: Colors,
) -> Element<'a, Message> {
    let chevron = if expanded {
        lucide::CHEVRON_DOWN
    } else {
        lucide::CHEVRON_RIGHT
    };
    let content = row![
        text(label)
            .size(TypeScale::CAPTION)
            .font(style::font_medium(locale))
            .color(cs.muted),
        Space::new().width(Fill),
        text(count.to_string())
            .size(TypeScale::MICRO)
            .color(cs.faint),
        toggle.as_ref().map(|_| chevron.sized(12).color(cs.faint)),
    ]
    .align_y(Center)
    .spacing(6);
    let inner: Element<'a, Message> = if let Some(toggle) = toggle {
        style::control_with(content, ButtonStyle::Quiet)
            .width(Fill)
            .size(Size::Sm)
            .padding_x(7.0)
            .on_press(toggle)
            .into()
    } else {
        container(content).width(Fill).padding([4, 8]).into()
    };
    container(inner)
        .padding(Padding::ZERO.top(6).bottom(1))
        .width(Fill)
        .into()
}
