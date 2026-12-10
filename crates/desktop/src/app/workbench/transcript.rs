use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use ice_code_server::local::{
    Session,
    diff::{self, TurnFile},
};
use iced::{
    Element, Fill, Padding, Task, clipboard,
    widget::{Container, Space, Stack, column, container, image, markdown, row, scrollable, text},
};
use shadcn_iced::{
    dialog,
    icon::lucide,
    primitive::{Layer, layer::Animation},
    scroll_area::scroll_area,
};
use t3coder_core::orchestration::{
    ActivityStatus, AssistantMessage, Attachment, Thread, TimelineEntry,
};
use uuid::Uuid;

use super::{composer::PendingMessage, gallery, right_panel::patch};
use crate::app::{
    i18n::Locale,
    motion,
    style::{self, ButtonStyle, Colors, Radius, ShadowLevel, TypeScale},
};

mod cards;
mod link_menu;
pub(super) mod media;
pub(super) mod navigation;
mod prose;
mod selection;
mod visualization;

pub(super) const RAIL_WIDTH: f32 = navigation::WIDTH;

pub(super) struct Conversation<'a> {
    pub(super) thread: Option<&'a Thread>,
    pub(super) pending: Option<&'a PendingMessage>,
}

#[derive(Clone, Copy)]
pub(super) struct MessageColumn {
    pub(super) left: f32,
    pub(super) width: f32,
}

impl MessageColumn {
    pub(super) fn place<'a, M: 'a>(self, content: impl Into<Element<'a, M>>) -> Container<'a, M> {
        container(container(content).width(self.width))
            .padding(Padding::ZERO.left(self.left))
            .width(Fill)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) enum Disclosure {
    Work(Uuid, usize),
    Activity(Uuid, String),
    Folder(Uuid, String),
}

#[derive(Clone, Debug)]
pub(in crate::app) enum Message {
    Scrolled {
        thread: String,
        remaining: f32,
        position: f32,
    },
    Jump(String),
    ReadingAnchor {
        thread: String,
        position: f32,
        anchor: Option<(iced::widget::Id, f32)>,
    },
    Located {
        thread: String,
        message: String,
        position: Option<f32>,
    },
    Latest,
    Copy(String),
    CopyTurn(Uuid),
    Fork {
        thread_id: String,
        run_id: Uuid,
    },
    OpenLink(String),
    OpenFileInEditor(super::file_actions::Link),
    RevealFile(std::path::PathBuf),
    Toggle(Disclosure),
    WrapCode(prose::CodeKey),
    Inspect(gallery::Selection),
    InlineImage(usize),
    ChartLoaded {
        path: String,
        request: Uuid,
        result: Result<std::sync::Arc<visualization::Document>, String>,
    },
    SelectChart(Uuid, usize, usize),
    OpenVisualization(std::sync::Arc<visualization::Document>),
    ImageLoaded {
        source: String,
        request: Uuid,
        result: Result<image::Handle, String>,
    },
    RevealAttachment(Attachment),
    InspectDiff(Uuid, Option<usize>),
    ClosePreview,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ForkButton {
    Hidden,
    Ready,
    Pending,
}

enum Preview {
    Diff(Uuid, Option<usize>),
}

use visualization::{Block, Reply};

struct Changes {
    source: String,
    files: Vec<TurnFile>,
}

pub(super) struct Transcript {
    thread: Option<String>,
    follow: bool,
    position: f32,
    anchor: Option<(iced::widget::Id, f32)>,
    pending_jump: Option<String>,
    prompts: HashMap<String, (Uuid, markdown::Content)>,
    replies: HashMap<Uuid, Reply>,
    charts: visualization::Charts,
    pub(super) images: media::Images,
    changes: HashMap<Uuid, Changes>,
    expanded: HashSet<Disclosure>,
    disclosure_springs: motion::SpringMap<Disclosure>,
    jump_latest: motion::Presence,
    wrap_overrides: HashSet<prose::CodeKey>,
    preview: Option<Preview>,
    closing_preview: Option<Preview>,
    preview_presence: motion::Presence,
}

impl Default for Transcript {
    fn default() -> Self {
        Self {
            thread: None,
            follow: true,
            position: 0.0,
            anchor: None,
            pending_jump: None,
            prompts: HashMap::new(),
            replies: HashMap::new(),
            charts: Default::default(),
            images: media::Images::default(),
            changes: HashMap::new(),
            expanded: HashSet::new(),
            disclosure_springs: motion::SpringMap::new(motion::SpringParams::SNAPPY),
            jump_latest: motion::Presence::closed(motion::SpringParams::MICRO),
            wrap_overrides: HashSet::new(),
            preview: None,
            closing_preview: None,
            preview_presence: motion::Presence::closed(motion::SpringParams::SNAPPY),
        }
    }
}

impl Transcript {
    pub(super) fn is_animating(&self) -> bool {
        self.disclosure_springs.is_animating()
            || self.jump_latest.is_animating()
            || self.preview_presence.is_animating()
    }

    pub(super) fn advance_motion(&mut self, dt: f32) {
        self.disclosure_springs.advance(dt, true);
        self.jump_latest.step(dt);
        self.preview_presence.step(dt);
        if self.preview_presence.is_dismissed() {
            self.closing_preview = None;
        }
    }

    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(super) fn dismiss(&mut self) -> bool {
        let Some(previous) = self.preview.take() else {
            return false;
        };
        if motion::is_enabled() {
            self.closing_preview = Some(previous);
            self.preview_presence.hide();
        } else {
            self.closing_preview = None;
            self.preview_presence.snap(false);
        }
        true
    }

    fn set_follow(&mut self, follow: bool) {
        self.follow = follow;
        self.jump_latest.set_open(!follow);
    }

    pub(super) fn sync(
        &mut self,
        thread: Option<&Thread>,
        directory: Option<&Path>,
    ) -> Task<Message> {
        self.sync_conversation(thread, directory, true)
    }

    pub(super) fn sync_remote(&mut self, thread: Option<&Thread>) -> Task<Message> {
        self.sync_conversation(thread, None, false)
    }

    fn sync_conversation(
        &mut self,
        thread: Option<&Thread>,
        directory: Option<&Path>,
        load_images: bool,
    ) -> Task<Message> {
        if self.thread.as_deref() != thread.map(|thread| thread.id.as_str()) {
            self.reset();
            self.thread = thread.map(|thread| thread.id.clone());
        }
        let Some(thread) = thread else {
            return Task::none();
        };
        if self.images.set_directory(directory) {
            self.charts = Default::default();
        }
        for run in &thread.runs {
            self.prompts
                .entry(run.message_id.clone())
                .or_insert_with(|| (run.id, markdown::Content::parse(&run.prompt)));
            for steer in &run.steering {
                self.prompts
                    .entry(steer.id.clone())
                    .or_insert_with(|| (Uuid::new_v4(), markdown::Content::parse(&steer.text)));
            }
            // Providers can replace the patch several times before the turn settles.
            if let Some(source) = run.diff.as_ref().filter(|_| !run.status.is_active()) {
                if self
                    .changes
                    .get(&run.id)
                    .is_none_or(|changes| &changes.source != source)
                {
                    self.changes.insert(
                        run.id,
                        Changes {
                            source: source.clone(),
                            files: diff::turn_files(source).unwrap_or_default(),
                        },
                    );
                }
            } else {
                self.changes.remove(&run.id);
            }
            for reply in &run.replies {
                let cached = self.replies.entry(reply.id).or_default();
                cached.sync(&reply.text);
            }
        }
        let sources = self
            .prompts
            .values()
            .map(|(_, document)| document)
            .chain(self.replies.values().flat_map(|reply| reply.documents()));
        let images = Task::batch(
            sources
                .filter(|_| load_images)
                .flat_map(|document| document.images())
                .map(|source| self.images.load(source, false)),
        );
        let scroll = if self.follow {
            latest(&thread.id)
        } else {
            Task::none()
        };
        let charts = Task::batch(
            self.replies
                .values()
                .flat_map(|reply| reply.paths())
                .filter_map(|path| self.charts.load(directory?, path)),
        );
        Task::batch([images, charts, scroll])
    }

    pub(super) fn resume(&self) -> Task<Message> {
        self.thread.as_deref().map_or_else(Task::none, |thread| {
            if self.follow {
                latest(thread)
            } else if let Some((id, offset)) = &self.anchor {
                let thread = thread.to_owned();
                let fallback = self.position;
                let offset = *offset;
                crate::app::scrolling::locate(navigation::transcript_id(&thread), id.clone()).then(
                    move |top| {
                        navigation::scroll_to(
                            &thread,
                            top.map_or(fallback, |y| (y + offset).max(0.0)),
                        )
                    },
                )
            } else {
                navigation::scroll_to(thread, self.position)
            }
        })
    }

    pub(super) fn follow_latest(&mut self, thread: &str) -> Task<Message> {
        self.pending_jump = None;
        self.set_follow(true);
        latest(thread)
    }

    pub(super) fn update(
        &mut self,
        message: Message,
        thread: Option<&Thread>,
        session: Option<&Session>,
    ) -> Task<Message> {
        match message {
            Message::Scrolled {
                thread: id,
                remaining,
                position,
            } => {
                if self.thread.as_ref() == Some(&id) && self.pending_jump.is_none() {
                    self.set_follow(remaining <= 28.0);
                    self.position = position;
                    if !self.follow
                        && let Some(thread) = thread
                    {
                        let anchors =
                            thread
                                .runs
                                .iter()
                                .flat_map(|run| {
                                    std::iter::once(navigation::message_id(&id, &run.message_id))
                                        .chain(run.replies.iter().map(|r| {
                                            navigation::message_id(&id, &r.id.to_string())
                                        }))
                                        .chain(
                                            run.steering
                                                .iter()
                                                .map(|s| navigation::message_id(&id, &s.id)),
                                        )
                                })
                                .collect();
                        return crate::app::scrolling::reading_anchor(
                            navigation::transcript_id(&id),
                            anchors,
                            position,
                        )
                        .map(move |anchor| Message::ReadingAnchor {
                            thread: id.clone(),
                            position,
                            anchor,
                        });
                    }
                }
            }
            Message::ReadingAnchor {
                thread,
                position,
                anchor,
            } => {
                if self.thread.as_ref() == Some(&thread)
                    && self.position == position
                    && !self.follow
                {
                    self.anchor = anchor;
                }
            }
            Message::Jump(message) => {
                if let Some(thread) = &self.thread {
                    let task = navigation::jump(thread, &message);
                    self.set_follow(false);
                    self.pending_jump = Some(message);
                    return task;
                }
            }
            Message::Located {
                thread,
                message,
                position,
            } if self.thread.as_ref() == Some(&thread)
                && self.pending_jump.as_ref() == Some(&message) =>
            {
                self.pending_jump = None;
                if let Some(position) = position {
                    self.position = position;
                    self.anchor = Some((navigation::message_id(&thread, &message), 0.0));
                    return navigation::scroll_to(&thread, position);
                }
            }
            Message::Located { .. } => {}
            Message::Latest => {
                self.pending_jump = None;
                self.set_follow(true);
                if let Some(thread) = &self.thread {
                    return latest(thread);
                }
            }
            Message::Copy(text) => return clipboard::write(text),
            Message::CopyTurn(id) => {
                if let Some(run) = thread.and_then(|thread| {
                    thread
                        .runs
                        .iter()
                        .find(|run| run.id == id && !run.status.is_active())
                }) {
                    let reply = run
                        .replies
                        .iter()
                        .map(|reply| reply.text.as_str())
                        .filter(|text| !text.trim().is_empty())
                        .collect::<Vec<_>>()
                        .join("\n\n");
                    if !reply.is_empty() {
                        return clipboard::write(reply);
                    }
                }
            }
            Message::OpenFileInEditor(_)
            | Message::OpenVisualization(_)
            | Message::RevealFile(_)
            | Message::OpenLink(_)
            | Message::Fork { .. } => {}
            Message::Toggle(key) => {
                if self.expanded.remove(&key) {
                    self.disclosure_springs.animate_to(key, 1.0, 0.0);
                } else {
                    self.expanded.insert(key.clone());
                    self.disclosure_springs.animate_to(key, 0.0, 1.0);
                }
            }
            Message::WrapCode(key) => {
                if !self.wrap_overrides.remove(&key) {
                    self.wrap_overrides.insert(key);
                }
            }
            // The workbench opens image galleries over the whole window.
            Message::Inspect(_) | Message::InlineImage(_) => {}
            Message::ChartLoaded {
                path,
                request,
                result,
            } => {
                if self.charts.finish(path, request, result)
                    && self.follow
                    && let Some(thread) = &self.thread
                {
                    return latest(thread);
                }
            }
            Message::SelectChart(reply, block, index) => {
                if let Some(Block::Chart { selected, .. }) = self
                    .replies
                    .get_mut(&reply)
                    .and_then(|reply| reply.blocks.get_mut(block))
                {
                    *selected = index;
                }
            }
            Message::ImageLoaded {
                source,
                request,
                result,
            } => {
                if self.images.finish(source, request, result)
                    && self.follow
                    && let Some(thread) = &self.thread
                {
                    return latest(thread);
                }
            }
            Message::RevealAttachment(file) => {
                if let Some(path) = session.and_then(|session| session.attachment_file(&file))
                    && let Some(folder) = path.parent()
                {
                    let _ = open::that_detached(folder);
                }
            }
            Message::InspectDiff(id, file) => {
                let opening = self.preview.is_none();
                self.preview = Some(Preview::Diff(id, file));
                self.closing_preview = None;
                if opening {
                    self.preview_presence.restart_open();
                } else {
                    self.preview_presence.show();
                }
            }
            Message::ClosePreview => {
                let _ = self.dismiss();
            }
        }
        Task::none()
    }

    pub(super) fn rail<'a>(
        &self,
        thread: &'a Thread,
        locale: Locale,
        cs: Colors,
    ) -> Element<'a, Message> {
        let active = self.active_run_message_id(thread);
        navigation::rail(thread, active, locale, cs)
    }

    fn active_run_message_id<'a>(&self, thread: &'a Thread) -> Option<&'a str> {
        if self.follow {
            return thread.runs.last().map(|run| run.message_id.as_str());
        }
        let (anchor_id, _) = self.anchor.as_ref()?;
        thread
            .runs
            .iter()
            .find(|run| {
                navigation::message_id(&thread.id, &run.message_id) == *anchor_id
                    || run.replies.iter().any(|reply| {
                        navigation::message_id(&thread.id, &reply.id.to_string()) == *anchor_id
                    })
                    || run
                        .steering
                        .iter()
                        .any(|steer| navigation::message_id(&thread.id, &steer.id) == *anchor_id)
            })
            .map(|run| run.message_id.as_str())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn view<'a>(
        &'a self,
        conversation: Conversation<'a>,
        session: Option<&Session>,
        locale: Locale,
        cs: Colors,
        preferences: crate::app::settings::Preferences,
        message_column: MessageColumn,
        fork: ForkButton,
    ) -> Element<'a, Message> {
        let tt = locale.transcript();
        let Conversation { thread, pending } = conversation;
        let runs = thread.map_or(&[][..], |thread| thread.runs.as_slice());
        let pending =
            pending.filter(|pending| !runs.iter().rev().any(|run| run.message_id == pending.id));
        let thread_id = thread
            .filter(|_| !runs.is_empty())
            .map(|thread| thread.id.as_str())
            .or_else(|| pending.map(|message| message.thread.as_str()));
        let Some(thread_id) = thread_id else {
            let badge = style::bordered_surface(
                lucide::SQUARE_PEN.sized(18).color(cs.muted),
                cs.surface_subtle,
                cs.border_subtle,
                Radius::PILL,
            )
            .center(46);
            let empty_state = column![
                badge,
                text(tt.new_thread)
                    .size(TypeScale::SUBTITLE)
                    .font(style::font_heading(locale))
                    .color(cs.text),
            ]
            .spacing(10)
            .align_x(iced::Center);
            return message_column
                .place(container(empty_state).center(Fill))
                .height(Fill)
                .into();
        };
        let width = message_column.width;
        let mut turns = column![]
            .spacing((preferences.typography.chat_size() * 1.65).max(20.0))
            .width(Fill);
        let selection = selection::Document::default();
        let cards = cards::Cards {
            selection: &selection,
            disclosures: &self.disclosure_springs,
            locale,
            preferences,
            width,
            colors: cs,
        };
        let formatted = |id: &str| {
            let (key, document) = self.prompts.get(id)?;
            let items = document.items();
            (!items.is_empty()).then(|| {
                prose::view(
                    items,
                    *key,
                    locale,
                    cs,
                    preferences.typography,
                    &self.wrap_overrides,
                    &self.images,
                    &selection,
                )
            })
        };
        for run in runs {
            let prompt = cards.prompt(
                thread_id,
                cards::UserMessage {
                    id: &run.message_id,
                    text: &run.prompt,
                    time: &run.requested_at,
                    attachments: &run.attachments,
                    show_steer_marker: false,
                },
                formatted(&run.message_id),
                session,
            );
            let mut content = column![prompt]
                .spacing(preferences.typography.chat_size() * 0.8)
                .width(Fill);
            let mut group = 0;
            let mut has_live_group = false;
            let mut items = run
                .timeline()
                .into_iter()
                .filter(|entry| {
                    !matches!(entry, TimelineEntry::Activity(item) if
                    item.kind == t3coder_core::orchestration::ActivityKind::Reasoning &&
                    item.status == ActivityStatus::Completed &&
                    item.detail.as_deref().is_none_or(|s| s.trim().is_empty()))
                })
                .peekable();
            let mut previous_was_steer = false;
            while let Some(item) = items.next() {
                let show_steer_marker =
                    matches!(item, TimelineEntry::Steer(_)) && !previous_was_steer;
                previous_was_steer = matches!(item, TimelineEntry::Steer(_));
                match item {
                    TimelineEntry::Prompt => {}
                    TimelineEntry::Reply(reply) => {
                        content = content.push(self.reply(
                            thread_id,
                            reply,
                            locale,
                            cs,
                            preferences.typography,
                            &selection,
                        ));
                    }
                    TimelineEntry::Steer(message) => {
                        content = content.push(cards.prompt(
                            thread_id,
                            cards::UserMessage {
                                id: &message.id,
                                text: &message.text,
                                time: &message.created_at,
                                attachments: &message.attachments,
                                show_steer_marker,
                            },
                            formatted(&message.id),
                            session,
                        ));
                    }
                    TimelineEntry::Activity(first) => {
                        let mut actions = vec![first];
                        while let Some(TimelineEntry::Activity(action)) =
                            items.next_if(|i| matches!(i, TimelineEntry::Activity(_)))
                        {
                            actions.push(action);
                        }
                        // A reply or a steer closes the preceding group, even when a
                        // parallel command in it reports its result later.
                        let live = if run.status.is_active() && items.peek().is_none() {
                            actions
                                .iter()
                                .rev()
                                .copied()
                                .find(|item| item.status == ActivityStatus::Running)
                                .or_else(|| {
                                    actions.last().copied().filter(|item| {
                                        item.status == ActivityStatus::Completed
                                            && run.approvals.is_empty()
                                            && run.questions.is_empty()
                                    })
                                })
                        } else {
                            None
                        };
                        has_live_group |= live.is_some();
                        content =
                            content.push(cards.work(run, group, actions, live, &self.expanded));
                        group += 1;
                    }
                }
            }
            if group == 0 || (run.status.is_active() && !has_live_group) {
                content = content.push(cards.work(run, group, Vec::new(), None, &self.expanded));
            }
            if let Some(changes) = self.changes.get(&run.id).filter(|c| !c.files.is_empty()) {
                content = content.push(cards::changed_files(
                    run.id,
                    &changes.files,
                    &self.expanded,
                    &self.disclosure_springs,
                    preferences.typography.chat_size(),
                    locale,
                    cs,
                ));
            }
            if let Some(error) = &run.error {
                let accent_bar = style::surface(Space::new().width(3).height(Fill), cs.danger, 1.5);
                let error_row = row![
                    accent_bar,
                    row![
                        lucide::CIRCLE_ALERT.sized(15).color(cs.danger),
                        selection.plain(
                            error,
                            preferences.typography.chat_size(),
                            iced::Font::DEFAULT,
                            Some(cs.danger),
                        ),
                    ]
                    .spacing(8)
                    .align_y(iced::Center)
                    .padding([9, 12])
                    .width(Fill),
                ]
                .width(Fill);
                content = content.push(
                    style::bordered_surface(
                        error_row,
                        cs.danger.scale_alpha(0.08),
                        cs.danger.scale_alpha(0.22),
                        Radius::LG,
                    )
                    .clip(true)
                    .width(Fill),
                );
            }
            content = content.extend(cards::turn_footer(
                run,
                thread_id,
                fork,
                preferences.time_format,
                locale,
                cs,
            ));
            turns = turns.push(content);
        }
        if let Some(pending) = pending {
            turns = turns.push(cards.pending(pending));
        }
        let body = message_column.place(container(turns).width(Fill).padding([14, 4]));
        let timeline = scroll_area(selection.area(thread_id, body.into()))
            .id(navigation::transcript_id(thread_id))
            .on_scroll(move |view| Message::Scrolled {
                thread: thread_id.to_owned(),
                remaining: view.content_bounds().height
                    - view.bounds().height
                    - view.absolute_offset().y,
                position: view.absolute_offset().y,
            })
            .height(Fill)
            .width(Fill);
        let mut base = Stack::new().push(timeline);
        let jump_visible = !self.follow;
        let jump_progress = self.jump_latest.progress();
        if self.jump_latest.is_mounted() {
            let pill_cs = cs.with_alpha(jump_progress);
            let latest = style::elevated_surface_alpha(
                style::control_with(
                    row![
                        lucide::ARROW_DOWN.sized(13).color(pill_cs.text),
                        text(tt.jump_to_latest)
                            .size(TypeScale::CAPTION)
                            .font(style::font_medium(locale))
                            .color(pill_cs.text),
                    ]
                    .align_y(iced::Center)
                    .spacing(5),
                    ButtonStyle::Plain,
                )
                .size(shadcn_iced::button::Size::Xs)
                .padding_x(10.0)
                .on_press(Message::Latest),
                pill_cs.elevated,
                pill_cs.border,
                Radius::PILL,
                ShadowLevel::Subtle,
                pill_cs.dark,
                pill_cs.opacity,
            );
            let pill = motion::reveal(
                iced::Vector::new(0.0, motion::lerp(5.0, 0.0, jump_progress)),
                1.0,
                jump_progress,
                container(latest).id("jump-to-latest"),
            )
            .interactive(jump_visible);
            base = base.push(
                message_column.place(
                    container(pill)
                        .center_x(Fill)
                        .align_bottom(Fill)
                        .padding(10),
                ),
            );
        }
        self.with_preview(base.into(), locale, cs)
    }

    fn reply<'a>(
        &'a self,
        thread: &str,
        reply: &'a AssistantMessage,
        locale: Locale,
        cs: Colors,
        typography: crate::app::settings::typography::Typography,
        selection: &selection::Document,
    ) -> Element<'a, Message> {
        let body = match self.replies.get(&reply.id) {
            Some(cached) if !cached.blocks.is_empty() => column(
                cached
                    .blocks
                    .iter()
                    .enumerate()
                    .map(|(i, block)| match block {
                        Block::Markdown(document) => prose::view(
                            document.items(),
                            reply.id,
                            locale,
                            cs,
                            typography,
                            &self.wrap_overrides,
                            &self.images,
                            selection,
                        ),
                        Block::Chart { path, selected } => self.charts.view(
                            path,
                            *selected,
                            reply.id,
                            i,
                            typography.chat_size(),
                            locale,
                            cs,
                        ),
                    }),
            )
            .spacing(typography.chat_size() * 0.75)
            .width(Fill)
            .into(),
            _ => selection.plain(
                &reply.text,
                typography.chat_size(),
                typography.chat_font.font(),
                None,
            ),
        };
        container(body)
            .id(navigation::message_id(thread, &reply.id.to_string()))
            .width(Fill)
            .into()
    }

    fn with_preview<'a>(
        &'a self,
        base: Element<'a, Message>,
        locale: Locale,
        cs: Colors,
    ) -> Element<'a, Message> {
        let tt = locale.transcript();
        let active_preview = self.preview.as_ref().or(self.closing_preview.as_ref());
        let progress = self.preview_presence.progress();
        let open = self.preview.is_some();
        let modal_cs = cs.with_alpha(motion::modal_opacity(progress, open));
        let content = match active_preview {
            Some(Preview::Diff(id, file)) => self.changes.get(id).map(|changes| {
                let selection = file.and_then(|index| changes.files.get(index));
                let (title, contents) = selection
                    .map_or((tt.turn_diff, changes.source.as_str()), |file| {
                        (file.path.as_str(), file.patch.contents.as_str())
                    });
                let body = if contents.is_empty() {
                    text(tt.no_text_patch).color(modal_cs.muted).into()
                } else {
                    patch::view(contents, locale, modal_cs)
                };
                preview_panel(
                    title,
                    container(body)
                        .max_height(560.0)
                        .height(Fill)
                        .width(Fill)
                        .into(),
                    1040.0,
                    modal_cs,
                )
            }),
            None => None,
        };
        let open = open && content.is_some();
        let mounted = self.preview_presence.is_mounted() && content.is_some();
        let backdrop_alpha = motion::backdrop_alpha(progress, cs.dark);
        let content: Option<Element<'a, Message>> =
            content.map(|panel| motion::modal_reveal(progress, open, panel).into());
        Layer::new(
            base,
            content.unwrap_or_else(|| Space::new().into()),
            mounted,
        )
        .animation(Animation::None)
        .padding(dialog::LAYER_PADDING)
        .backdrop_with(move |_| iced::Color::BLACK.scale_alpha(backdrop_alpha))
        .on_dismiss(Message::ClosePreview)
        .into()
    }
}

fn preview_panel<'a>(
    title: &str,
    content: Element<'a, Message>,
    width: f32,
    cs: Colors,
) -> Element<'a, Message> {
    let header = row![
        text(title.to_owned())
            .size(TypeScale::SUBTITLE)
            .font(shadcn_iced::font::semibold())
            .color(cs.text)
            .width(Fill),
        dialog::close_button(Some(Message::ClosePreview)),
    ]
    .spacing(8)
    .align_y(iced::Center);
    style::elevated_surface_alpha(
        column![header, style::hairline_h(cs.border_subtle, 0.0), content]
            .padding(16)
            .spacing(10)
            .width(Fill),
        cs.elevated,
        cs.border,
        Radius::XL,
        ShadowLevel::Modal,
        cs.dark,
        cs.opacity,
    )
    .max_width(width)
    .width(Fill)
    .into()
}

fn latest(thread: &str) -> Task<Message> {
    iced::widget::operation::snap_to(
        navigation::transcript_id(thread),
        scrollable::RelativeOffset::END,
    )
}
