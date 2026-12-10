use std::collections::{BTreeMap, HashSet};

use ice_code_server::local::{
    Session,
    diff::{PatchKind, TurnFile},
};
use iced::{
    Center, ContentFit, Element, Fill, Right,
    widget::{Space, column, container, image, row, text},
};
use shadcn_iced::{attachment::attachment, button::Size, icon::lucide, tooltip::tooltip};
use t3coder_core::orchestration::{
    Activity, ActivityKind, ActivityStatus, Attachment, AttachmentKind, Run, RunStatus,
};
use time::{OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};
use uuid::Uuid;

use super::super::gallery;
use super::{Disclosure, ForkButton, Message, navigation};
mod activity;
use crate::app::{
    i18n::Locale,
    motion,
    settings::{Preferences, TimeFormat, typography::TextFont},
    style::{self, ButtonStyle, Colors, Radius, TypeScale},
};

pub(super) struct UserMessage<'a> {
    pub(super) id: &'a str,
    pub(super) text: &'a str,
    pub(super) time: &'a str,
    pub(super) attachments: &'a [Attachment],
    pub(super) show_steer_marker: bool,
}

pub(super) struct Cards<'a> {
    pub(super) selection: &'a super::selection::Document,
    pub(super) disclosures: &'a motion::SpringMap<Disclosure>,
    pub(super) locale: Locale,
    pub(super) preferences: Preferences,
    pub(super) width: f32,
    pub(super) colors: Colors,
}

impl Cards<'_> {
    pub(super) fn pending<'a>(&self, pending: &'a super::PendingMessage) -> Element<'a, Message> {
        let size = self.preferences.typography.chat_size();
        let mut content = column![].spacing(size * 0.8).width(Fill);
        for file in &pending.files {
            let path = file.path();
            let name = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy();
            content = content.push(container(text(name).size(size)).align_right(Fill));
        }
        let prompt = self.prompt(
            &pending.thread,
            UserMessage {
                id: &pending.id,
                text: &pending.prompt,
                time: &pending.time,
                attachments: &[],
                show_steer_marker: false,
            },
            None,
            None,
        );
        content
            .push(prompt)
            .push(
                container(activity::animated(
                    self.locale.transcript().starting.into(),
                    size,
                    self.colors,
                ))
                .padding([3, 4]),
            )
            .into()
    }

    pub(super) fn prompt<'a>(
        &self,
        thread: &str,
        message: UserMessage<'a>,
        formatted: Option<Element<'a, Message>>,
        session: Option<&Session>,
    ) -> Element<'a, Message> {
        let tt = self.locale.transcript();
        let preferences = self.preferences;
        let width = self.width;
        let cs = self.colors;
        let typography = preferences.typography;
        let size = typography.chat_size();
        let mut card = column![].width(Fill).spacing(size * 0.5).align_x(Right);
        if message.show_steer_marker {
            let label_size = (size * 0.85).max(8.0);
            let marker = row![
                lucide::REDO_2.sized(label_size).color(cs.muted),
                text(tt.steer).size(label_size).color(cs.muted),
            ]
            .spacing(4)
            .align_y(Center);
            card = card.push(tooltip(
                container(marker).padding([0, 4]),
                tt.steered_active_turn,
            ));
        }
        if !message.attachments.is_empty() {
            let max_width = (width * 0.78).min(322.0);
            let mut files = column![].align_x(Right).spacing(size * 0.5).width(Fill);
            let mut images = Vec::new();
            let previews: Vec<_> = message
                .attachments
                .iter()
                .map(|file| {
                    let session = session.filter(|_| file.kind == AttachmentKind::Image)?;
                    let thumb = session
                        .attachment_preview(file)
                        .filter(|path| path.is_file());
                    let original = session.attachment_file(file).filter(|path| path.is_file());
                    let path = original.or_else(|| thumb.clone())?;
                    let thumbnail = thumb.unwrap_or_else(|| path.clone());
                    let index = images.len();
                    images.push(gallery::Item {
                        name: file.name.clone(),
                        source: gallery::Source::Attachment(path),
                    });
                    Some((index, thumbnail))
                })
                .collect();
            let images: std::sync::Arc<[_]> = images.into();
            for (file, preview) in message.attachments.iter().zip(previews) {
                if let Some((index, path)) = preview {
                    let thumb = image(path)
                        .width(max_width.min(240.0))
                        .height(144.0)
                        .content_fit(ContentFit::Contain)
                        .border_radius(10.0);
                    files = files.push(gallery::thumbnail(
                        thumb,
                        Message::Inspect(gallery::Selection {
                            items: images.clone(),
                            index,
                        }),
                    ));
                } else {
                    files = files.push(attachment_card(file, session, max_width, self.locale));
                }
            }
            card = card.push(container(files).align_right(Fill));
        }
        if !message.text.trim().is_empty() {
            let chat_font = if typography.chat_font == TextFont::Default {
                style::font_ui(self.locale)
            } else {
                typography.chat_font.font()
            };
            let body = formatted
                .unwrap_or_else(|| self.selection.plain(message.text, size, chat_font, None));
            card = card.push(
                style::bordered_surface(body, cs.surface_subtle, cs.border_subtle, Radius::LG)
                    .max_width(width * 0.8)
                    .padding([10.0, 14.0]),
            );
        }
        let mut meta = row![].spacing(4).align_y(Center);
        let show_time = preferences.show_timestamps && !message.time.is_empty();
        if show_time {
            meta = meta.push(time_label(message.time, preferences.time_format, cs));
        }
        if !message.text.is_empty() {
            meta = meta.push(copy(message.text, tt.copy_message));
        }
        if !message.text.is_empty() || show_time {
            card = card.push(meta);
        }
        container(card)
            .id(navigation::message_id(thread, message.id))
            .width(Fill)
            .into()
    }

    pub(super) fn work<'a>(
        &self,
        run: &Run,
        group: usize,
        items: Vec<&'a Activity>,
        live: Option<&Activity>,
        expanded: &HashSet<Disclosure>,
    ) -> Element<'a, Message> {
        let cs = self.colors;
        let font_size = self.preferences.typography.chat_size();
        let key = Disclosure::Work(run.id, group);
        let opened = expanded.contains(&key);
        let progress = self.disclosures.progress(&key, opened);
        let label: Element<'_, Message> = if let Some(item) = live {
            activity::animated(activity::current(item, self.locale), font_size, cs)
        } else if items.is_empty() && run.status.is_active() {
            activity::animated(duration(run, self.locale), font_size, cs)
        } else {
            let title = if items.is_empty() {
                duration(run, self.locale)
            } else {
                activity::summary(&items, self.locale)
            };
            row![
                lucide::SPARKLES.sized(13).color(cs.faint),
                text(title).size(font_size).color(cs.muted),
            ]
            .align_y(Center)
            .spacing(6)
            .into()
        };
        let main: Element<'_, Message> = if items.is_empty() {
            container(label).padding([4, 6]).into()
        } else {
            let arrow = if opened {
                lucide::CHEVRON_DOWN
            } else {
                lucide::CHEVRON_RIGHT
            };
            shadcn_iced::primitive::Pressable::new(
                row![label, arrow.sized(13).color(cs.faint)]
                    .align_y(Center)
                    .spacing(6),
            )
            .padding([5.0, 8.0])
            .focusable(true)
            .style(|theme, status| {
                shadcn_iced::button::style(theme, status, shadcn_iced::button::Variant::Ghost)
            })
            .on_press(Message::Toggle(key))
            .into()
        };
        let mut card = column![main].width(Fill);
        if !items.is_empty() && (opened || progress > 0.001) {
            let entries = items
                .into_iter()
                .map(|item| activity::entry(self, item, run.id, expanded));
            let rail = style::surface(Space::new().width(1.5).height(Fill), cs.border, 1.0);
            let timeline_body = row![
                container(rail).padding(iced::Padding::ZERO.left(12.0).top(4.0).bottom(4.0)),
                iced::widget::Column::with_children(entries)
                    .spacing(2)
                    .width(Fill),
            ]
            .spacing(10)
            .padding(iced::Padding::ZERO.top(4.0).right(4.0).bottom(2.0))
            .width(Fill);
            card = card.push(motion::collapse(progress, opened, timeline_body).fade(true));
        }
        card.into()
    }
}

fn attachment_card<'a>(
    file: &Attachment,
    session: Option<&Session>,
    width: f32,
    locale: Locale,
) -> Element<'a, Message> {
    attachment(super::super::sidebar::short(&file.name, 38))
        .icon(if file.kind == AttachmentKind::Image {
            lucide::IMAGE
        } else {
            lucide::FILE_TEXT
        })
        .description(file_description(file))
        .width(width.min(257.0))
        .action(style::icon_button(
            lucide::FOLDER_OPEN,
            locale.transcript().show_in_folder,
            ButtonStyle::Quiet,
            session.map(|_| Message::RevealAttachment(file.clone())),
        ))
        .into()
}

fn file_description(file: &Attachment) -> String {
    if file.bytes < 1024 {
        format!("{} B", file.bytes)
    } else if file.bytes < 1024 * 1024 {
        format!("{:.1} KB", file.bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", file.bytes as f64 / (1024.0 * 1024.0))
    }
}

pub(super) fn changed_files<'a>(
    run: Uuid,
    files: &'a [TurnFile],
    expanded: &HashSet<Disclosure>,
    disclosures: &motion::SpringMap<Disclosure>,
    chat_size: f32,
    locale: Locale,
    cs: Colors,
) -> Element<'a, Message> {
    let tt = locale.transcript();
    let size = (chat_size * 0.92).clamp(TypeScale::CAPTION, 20.0);
    let gap = (size * 0.45).max(5.0);
    let (added, removed) = totals(files);
    let title = locale.changed_files_count(files.len());
    let mut body = column![
        row![
            lucide::FILE_DIFF.sized(14).color(cs.muted),
            text(title)
                .size(TypeScale::UI)
                .font(style::font_heading(locale))
                .color(cs.text),
            stats(added, removed, size, cs),
            Space::new().width(Fill),
            style::control_with(
                row![
                    text(tt.open_diff).size(TypeScale::CAPTION).color(cs.muted),
                    lucide::ARROW_UP_RIGHT.sized(13).color(cs.muted)
                ]
                .align_y(Center)
                .spacing(4),
                ButtonStyle::Quiet,
            )
            .size(Size::Xs)
            .padding_x(6.0)
            .on_press(Message::InspectDiff(run, None)),
        ]
        .align_y(Center)
        .spacing(8),
        style::hairline_h(cs.border_subtle, 0.0),
    ]
    .spacing(6);
    let mut groups = BTreeMap::<&str, Vec<(usize, &TurnFile)>>::new();
    for (index, file) in files.iter().enumerate() {
        let group = file.path.rsplit_once('/').map_or("", |(parent, _)| parent);
        groups.entry(group).or_default().push((index, file));
    }
    for (group, rows) in groups {
        let key = Disclosure::Folder(run, group.to_owned());
        let grouped = !group.is_empty() && rows.len() > 1;
        let open = !grouped || expanded.contains(&key);
        let progress = if grouped {
            disclosures.progress(&key, open)
        } else {
            1.0
        };
        if grouped {
            let (added, removed) = rows
                .iter()
                .map(|(_, file)| lines(file))
                .fold((0, 0), |(add, del), (a, d)| (add + a, del + d));
            let label = row![
                if open {
                    lucide::CHEVRON_DOWN
                } else {
                    lucide::CHEVRON_RIGHT
                }
                .sized(size)
                .color(cs.muted),
                lucide::FOLDER.sized(size + 2.0).color(cs.muted),
                container(
                    text(super::super::sidebar::short(group, 64))
                        .size(size)
                        .color(cs.muted)
                        .wrapping(text::Wrapping::None)
                )
                .width(Fill)
                .clip(true),
                stats(added, removed, size, cs),
            ]
            .spacing(gap)
            .align_y(Center)
            .width(Fill);
            body = body.push(change_row(label, Message::Toggle(key), gap));
        }
        if open || progress > 0.001 {
            let mut entries = Vec::with_capacity(rows.len());
            for (index, file) in rows {
                let name = file.path.rsplit('/').next().unwrap_or(&file.path);
                let (added, removed) = lines(file);
                let label = row![
                    grouped.then(|| Space::new().width(size + 2.0)),
                    lucide::FILE.sized(size + 2.0).color(cs.muted),
                    container(
                        row![
                            text(name)
                                .size(size)
                                .color(cs.text)
                                .wrapping(text::Wrapping::None),
                            (!grouped && !group.is_empty()).then(|| text(group)
                                .size(size * 0.92)
                                .color(cs.muted)
                                .wrapping(text::Wrapping::None)),
                        ]
                        .align_y(Center)
                        .spacing(gap * 1.5)
                    )
                    .width(Fill)
                    .clip(true),
                    stats(added, removed, size, cs),
                ]
                .spacing(gap)
                .align_y(Center)
                .width(Fill);
                entries.push(
                    tooltip(
                        change_row(label, Message::InspectDiff(run, Some(index)), gap),
                        file.path.as_str(),
                    )
                    .into(),
                );
            }
            if grouped {
                body = body.push(
                    motion::collapse(
                        progress,
                        open,
                        iced::widget::Column::with_children(entries)
                            .spacing(1)
                            .width(Fill),
                    )
                    .fade(true),
                );
            } else {
                body = body.extend(entries);
            }
        }
    }
    style::bordered_surface(body, cs.surface, cs.border_subtle, Radius::LG)
        .padding([10, 12])
        .width(Fill)
        .into()
}

fn change_row<'a>(
    label: impl Into<Element<'a, Message>>,
    action: Message,
    gap: f32,
) -> Element<'a, Message> {
    shadcn_iced::primitive::Pressable::new(label)
        .focusable(true)
        .width(Fill)
        .padding([gap * 0.7, gap])
        .style(|theme, status| {
            shadcn_iced::button::style(theme, status, shadcn_iced::button::Variant::Ghost)
        })
        .on_press(action)
        .into()
}

fn lines(file: &TurnFile) -> (usize, usize) {
    match file.patch.kind {
        PatchKind::Text { added, removed } => (added, removed),
        _ => (0, 0),
    }
}

fn totals(files: &[TurnFile]) -> (usize, usize) {
    files
        .iter()
        .map(lines)
        .fold((0, 0), |(add, del), (a, d)| (add + a, del + d))
}

fn stats<'a>(added: usize, removed: usize, size: f32, cs: Colors) -> Element<'a, Message> {
    row![
        (added > 0).then(|| text(format!("+{added}"))
            .size(size * 0.94)
            .font(iced::Font::MONOSPACE)
            .color(cs.success)),
        (removed > 0).then(|| text(format!("−{removed}"))
            .size(size * 0.94)
            .font(iced::Font::MONOSPACE)
            .color(cs.danger)),
    ]
    .spacing(5)
    .into()
}

pub(super) fn turn_footer<'a>(
    run: &'a Run,
    thread: &str,
    fork: ForkButton,
    time_format: TimeFormat,
    locale: Locale,
    cs: Colors,
) -> Option<Element<'a, Message>> {
    let tt = locale.transcript();
    if run.status.is_active() {
        return None;
    }
    let has_reply = run
        .replies
        .iter()
        .any(|reply| !reply.text.trim().is_empty());
    let at = run
        .completed_at
        .as_deref()
        .into_iter()
        .chain(run.replies.last().map(|reply| reply.created_at.as_str()))
        .chain([run.requested_at.as_str()])
        .find(|at| !at.is_empty());
    if !has_reply && at.is_none() {
        return None;
    }
    let copy = has_reply.then(|| {
        style::icon_button(
            lucide::COPY,
            tt.copy_turn,
            ButtonStyle::Quiet,
            Some(Message::CopyTurn(run.id)),
        )
    });
    let fork_button = (has_reply
        && run.status == RunStatus::Completed
        && fork != ForkButton::Hidden)
        .then(|| {
            style::icon_button(
                lucide::GIT_FORK,
                if fork == ForkButton::Pending {
                    tt.forking
                } else {
                    tt.fork_from_response
                },
                ButtonStyle::Quiet,
                (fork == ForkButton::Ready).then(|| Message::Fork {
                    thread_id: thread.to_owned(),
                    run_id: run.id,
                }),
            )
        });
    Some(
        row![
            copy,
            fork_button,
            at.map(|at| time_label(at, time_format, cs))
        ]
        .spacing(4)
        .align_y(Center)
        .into(),
    )
}

fn copy<'a>(value: &str, label: &'a str) -> Element<'a, Message> {
    style::icon_button(
        lucide::COPY,
        label,
        ButtonStyle::Quiet,
        Some(Message::Copy(value.to_owned())),
    )
}

fn duration(run: &Run, locale: Locale) -> String {
    let tt = locale.transcript();
    match run.status {
        RunStatus::Starting => tt.starting.into(),
        RunStatus::Running => tt.working.into(),
        RunStatus::Interrupted => tt.stopped.into(),
        RunStatus::Failed => tt.failed.into(),
        RunStatus::Completed => {
            let elapsed = OffsetDateTime::parse(&run.requested_at, &Rfc3339).ok().zip(
                run.completed_at
                    .as_deref()
                    .and_then(|end| OffsetDateTime::parse(end, &Rfc3339).ok()),
            );
            let Some((start, end)) = elapsed else {
                return tt.completed.into();
            };
            let seconds = (end - start).whole_seconds().max(1);
            locale.worked_for(seconds)
        }
    }
}

fn time_label(at: &str, format: TimeFormat, cs: Colors) -> Element<'_, Message> {
    let Ok(at) = OffsetDateTime::parse(at, &Rfc3339) else {
        return text(at).size(TypeScale::CAPTION).color(cs.faint).into();
    };
    let offset = UtcOffset::local_offset_at(at).unwrap_or(at.offset());
    let local = at.to_offset(offset);
    let clock = format.clock(local);
    let full = format!("{} {} {}", local.date(), local.time(), offset);
    tooltip(text(clock).size(TypeScale::CAPTION).color(cs.faint), full).into()
}
