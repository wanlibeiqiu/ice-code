use super::*;
use iced::widget::column;

pub(super) fn thought_preview(item: &Activity) -> Option<String> {
    use pulldown_cmark::{Event, Parser};
    if item.kind != ActivityKind::Reasoning {
        return None;
    }
    let line = item
        .detail
        .as_deref()?
        .lines()
        .map(str::trim)
        .find(|s| !s.is_empty())?;
    let mut plain = String::new();
    for event in Parser::new(line) {
        if let Event::Text(s) | Event::Code(s) = event {
            plain.push_str(&s);
        }
    }
    let label = if plain.trim().is_empty() {
        line
    } else {
        plain.trim()
    };
    Some(super::super::super::sidebar::short(label, 120))
}

pub(super) fn current(item: &Activity, locale: Locale) -> String {
    let tt = locale.transcript();
    if let Some((integration, tool)) = item.integration() {
        return locale.activity_using_integration(integration, tool);
    }
    if item.is_read() {
        return tt.reading_files.into();
    }
    match item.kind {
        ActivityKind::Reasoning => thought_preview(item).unwrap_or_else(|| tt.thinking.into()),
        ActivityKind::Command => locale.activity_running(&super::super::super::sidebar::short(
            display_command(&item.title),
            64,
        )),
        ActivityKind::Edit => tt.editing_files.into(),
        ActivityKind::Search => tt.searching.into(),
        ActivityKind::Plan => tt.planning.into(),
        ActivityKind::Tool => locale.activity_using_tool(&item.title),
        ActivityKind::Agent => item.title.clone(),
    }
}

// Condense the provider's PowerShell launcher in the live status only.
fn display_command(title: &str) -> &str {
    let Some((launcher, body)) = title.split_once(" -Command ") else {
        return title;
    };
    let launcher = launcher.to_ascii_lowercase();
    let executable = launcher.trim_start_matches('"');
    let executable = executable.split_once('"').map_or_else(
        || executable.split_whitespace().next().unwrap_or_default(),
        |(path, _)| path,
    );
    if !matches!(
        executable.rsplit(['/', '\\']).next(),
        Some("pwsh" | "pwsh.exe" | "powershell" | "powershell.exe")
    ) {
        return title;
    }
    let body = body.trim();
    for quote in ['"', '\''] {
        if let Some(inner) = body.strip_prefix(quote).and_then(|s| s.strip_suffix(quote)) {
            return inner;
        }
    }
    body
}

pub(super) fn summary(items: &[&Activity], locale: Locale) -> String {
    let mut integrations = std::collections::BTreeSet::new();
    let mut read_paths = std::collections::BTreeSet::new();
    let (mut reads, mut commands, mut edits, mut searches, mut tools, mut agents, mut plans) =
        (0, 0, 0, 0, 0, 0, 0);
    for item in items {
        if let Some((server, _)) = item.integration() {
            integrations.insert(server);
        } else if item.is_read() {
            if item.read_paths.is_empty() {
                reads += 1;
            } else {
                read_paths.extend(&item.read_paths);
            }
        } else {
            match item.kind {
                ActivityKind::Command => commands += 1,
                ActivityKind::Edit => edits += 1,
                ActivityKind::Search => searches += 1,
                ActivityKind::Tool => tools += 1,
                ActivityKind::Agent => agents += 1,
                ActivityKind::Plan => plans += 1,
                ActivityKind::Reasoning => {}
            }
        }
    }
    locale
        .activity_summary(
            integrations.into_iter(),
            commands,
            reads + read_paths.len(),
            edits,
            searches,
            tools,
            agents,
            plans,
        )
        .unwrap_or_else(|| {
            items
                .iter()
                .rev()
                .find_map(|item| thought_preview(item))
                .unwrap_or_else(|| locale.transcript().reasoning_fallback.into())
        })
}

pub(super) fn entry<'a>(
    cards: &Cards<'_>,
    item: &'a Activity,
    run: Uuid,
    expanded: &HashSet<Disclosure>,
) -> Element<'a, Message> {
    let cs = cards.colors;
    let size = cards.preferences.typography.chat_size();
    let gap = (size * 0.45).max(4.0);
    let icon = match item.kind {
        ActivityKind::Reasoning => lucide::BRAIN,
        ActivityKind::Plan => lucide::LIST_CHECKS,
        ActivityKind::Command => lucide::TERMINAL,
        ActivityKind::Edit => lucide::FILE_DIFF,
        ActivityKind::Tool => lucide::WRENCH,
        ActivityKind::Search => lucide::SEARCH,
        ActivityKind::Agent => lucide::BOT,
    };
    let color = match item.status {
        ActivityStatus::Failed => cs.danger,
        ActivityStatus::Interrupted => cs.muted.scale_alpha(0.6),
        _ => cs.muted,
    };
    let title = thought_preview(item)
        .unwrap_or_else(|| super::super::super::sidebar::short(&item.title.replace('\n', " "), 85));
    let mut header = row![
        icon.sized(size).color(color),
        container(
            text(title)
                .size(size)
                .color(color)
                .wrapping(text::Wrapping::None)
        )
        .clip(true),
    ]
    .align_y(Center)
    .spacing(gap);
    let Some(detail) = item.detail.as_deref() else {
        return container(header).padding([gap * 0.5, gap]).into();
    };
    let key = Disclosure::Activity(run, item.id.clone());
    let open = expanded.contains(&key);
    let progress = cards.disclosures.progress(&key, open);
    let arrow = if open {
        lucide::CHEVRON_DOWN
    } else {
        lucide::CHEVRON_RIGHT
    };
    header = header.push(arrow.sized(size).color(color));
    let toggle = change_row(header, Message::Toggle(key), gap);
    if !open && progress <= 0.001 {
        return toggle;
    }
    let body: Element<'a, Message> = match item.kind {
        ActivityKind::Command | ActivityKind::Tool | ActivityKind::Edit => {
            let tt = cards.locale.transcript();
            let title = if item.kind == ActivityKind::Command {
                tt.output
            } else {
                tt.details
            };
            let output = cards
                .selection
                .plain(detail, size, shadcn_iced::font::mono(), None);
            let scroll = crate::app::scrolling::vertical(output, |scroll| scroll.width(Fill));
            style::bordered_surface(
                column![
                    row![
                        text(title)
                            .size(size)
                            .font(shadcn_iced::font::medium())
                            .color(cs.muted),
                        Space::new().width(Fill),
                        copy(detail, tt.copy_output)
                    ]
                    .align_y(Center),
                    style::hairline_h(cs.border_subtle, 0.0),
                    container(scroll).max_height(240.0),
                ]
                .spacing(6),
                cs.surface_subtle,
                cs.border_subtle,
                Radius::MD,
            )
            .padding([8, 10])
            .into()
        }
        _ => style::bordered_surface(
            cards.selection.plain(
                detail,
                size,
                cards.preferences.typography.chat_font.font(),
                Some(cs.muted),
            ),
            cs.surface,
            cs.border_subtle,
            Radius::MD,
        )
        .padding([8, 10])
        .width(Fill)
        .into(),
    };
    column![
        toggle,
        motion::collapse(
            progress,
            open,
            container(body).padding(iced::Padding::ZERO.left(size + 2.0 * gap).bottom(6.0)),
        )
        .fade(true)
    ]
    .into()
}

pub(super) fn animated(label: String, size: f32, colors: Colors) -> Element<'static, Message> {
    row![
        motion::breathing_dot(colors.accent, 7.0).halo(true),
        text(label).size(size).color(colors.muted),
    ]
    .align_y(Center)
    .spacing(7)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_names_integrations_commands_and_distinct_read_files() {
        let item = |kind, title: &str, paths: &[&str]| Activity {
            id: title.into(),
            kind,
            title: title.into(),
            status: ActivityStatus::Completed,
            detail: None,
            read_paths: paths.iter().map(|p| (*p).to_owned()).collect(),
        };
        let mcp = item(ActivityKind::Tool, "mcp__realontext__search", &[]);
        let read = item(ActivityKind::Tool, "Read", &["a", "b", "a", "c", "d"]);
        let command = item(ActivityKind::Command, "cargo check", &[]);
        let reasoning = item(ActivityKind::Reasoning, "Reasoning", &[]);
        let mut public_thought = reasoning.clone();
        public_thought.detail = Some("**检查生成的图表**\n\n第二段摘要".into());
        assert_eq!(current(&public_thought, Locale::En), "检查生成的图表");
        assert_eq!(summary(&[&public_thought], Locale::En), "检查生成的图表");
        assert_eq!(current(&reasoning, Locale::En), "Thinking…");
        let mut group = vec![&mcp, &mcp, &reasoning, &read];
        group.extend(std::iter::repeat_n(&command, 23));
        assert_eq!(
            summary(&group, Locale::En),
            "Used realontext integration, ran 23 commands, and read 4 files"
        );
        let historical = item(
            ActivityKind::Command,
            r#"pwsh.exe -Command "Get-Content Cargo.toml""#,
            &[],
        );
        assert_eq!(summary(&[&historical], Locale::En), "Read 1 file");
    }
}
