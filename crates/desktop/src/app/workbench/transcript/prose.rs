use std::{
    cell::RefCell,
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
    sync::Arc,
};

use iced::{
    Center, Color, Element, Event, Fill, Length, Padding, Pixels, Rectangle, Renderer, Theme,
    advanced::{
        Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer,
        widget::{Operation, Tree},
    },
    border,
    widget::{Space, column, container, markdown, rich_text, row, text, text::Wrapping},
};
use shadcn_iced::{
    code_block::{Size, code_block},
    font,
    icon::lucide,
};
use uuid::Uuid;

use super::super::gallery;
use super::{Message, media};
use crate::app::{
    i18n::Locale,
    settings::typography::{TextFont, Typography},
    style::{self, ButtonStyle, Colors, Radius, TypeScale},
};

pub(super) const LINE_HEIGHT: f32 = 1.625;
// T3 uses a 0.65rem block margin with 0.875rem chat text.
const BLOCK_SPACING_EM: f32 = 0.65 / 0.875;
const TABLE_CELL_MAX_WIDTH: f32 = 384.0;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) struct CodeKey {
    message: Uuid,
    code: u64,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn view<'a>(
    items: &'a [markdown::Item],
    message: Uuid,
    locale: Locale,
    colors: Colors,
    typography: Typography,
    wrap_overrides: &'a HashSet<CodeKey>,
    images: &'a media::Images,
    selection: &super::selection::Document,
) -> Element<'a, Message> {
    let chat_font = if typography.chat_font == TextFont::Default {
        style::font_ui(locale)
    } else {
        typography.chat_font.font()
    };
    let prose = markdown::Style {
        font: chat_font,
        inline_code_highlight: markdown::Highlight {
            background: colors.surface_subtle.into(),
            border: border::rounded(Radius::XS)
                .width(1.0)
                .color(colors.border_subtle),
        },
        inline_code_padding: [1, 5].into(),
        inline_code_color: colors.text,
        inline_code_font: font::mono(),
        code_block_font: font::mono(),
        link_color: colors.accent,
    };
    let size = typography.chat_size();
    let settings = markdown::Settings {
        h1_size: Pixels(size + 7.0),
        h2_size: Pixels(size + 5.0),
        h3_size: Pixels(size + 3.0),
        h4_size: Pixels(size + 1.0),
        h5_size: Pixels(size + 1.0),
        h6_size: Pixels(size + 1.0),
        spacing: Pixels(size * BLOCK_SPACING_EM),
        ..markdown::Settings::with_text_size(Pixels(size), prose)
    };
    let gallery_items = Rc::new(RefCell::new(Vec::new()));
    let view = markdown::view_with(
        items,
        settings,
        &Viewer {
            message,
            locale,
            colors,
            selection: selection.clone(),
            wrap_overrides,
            wrap_code: typography.wrap_code,
            images,
            gallery_items: gallery_items.clone(),
            in_table: false,
        },
    );
    if gallery_items.borrow().is_empty() {
        return view;
    }
    let items: Arc<[_]> = gallery_items.take().into();
    view.map(move |msg| match msg {
        Message::InlineImage(index) => Message::Inspect(gallery::Selection {
            items: items.clone(),
            index,
        }),
        other => other,
    })
}

struct Viewer<'a> {
    selection: super::selection::Document,
    gallery_items: Rc<RefCell<Vec<gallery::Item>>>,
    message: Uuid,
    locale: Locale,
    colors: Colors,
    wrap_overrides: &'a HashSet<CodeKey>,
    wrap_code: bool,
    images: &'a media::Images,
    in_table: bool,
}

impl<'a> Viewer<'a> {
    fn links(&self, paragraph: Element<'a, String>, has_links: bool) -> Element<'a, Message> {
        let root = self.images.directory.as_deref().filter(|_| has_links);
        super::link_menu::wrap(
            paragraph,
            root,
            self.message,
            self.locale,
            <Self as markdown::Viewer<Message>>::on_link_click,
        )
    }
}

impl<'a> markdown::Viewer<'a, Message> for Viewer<'a> {
    fn on_link_click(url: markdown::Uri) -> Message {
        if media::image_link(&url) {
            Message::Inspect(gallery::Selection {
                items: Arc::from([gallery::Item {
                    name: media::image_name(&url),
                    source: gallery::Source::Markdown(url),
                }]),
                index: 0,
            })
        } else {
            Message::OpenLink(url)
        }
    }

    fn paragraph(
        &self,
        settings: markdown::Settings,
        text: &markdown::Text,
    ) -> Element<'a, Message> {
        let spans = text.spans(settings.style);
        let has_links = spans.iter().any(|span| span.link.is_some());
        let paragraph = rich_text(spans.clone())
            .size(settings.text_size)
            .line_height(LINE_HEIGHT)
            .wrapping(Wrapping::WordOrGlyph)
            .on_link_click(std::convert::identity);
        let paragraph = self.selection.rich(
            spans,
            settings.text_size,
            LINE_HEIGHT.into(),
            Wrapping::WordOrGlyph,
            self.links(paragraph.into(), has_links),
        );
        if self.in_table {
            container(paragraph).max_width(TABLE_CELL_MAX_WIDTH).into()
        } else {
            paragraph
        }
    }

    fn heading(
        &self,
        mut settings: markdown::Settings,
        level: &'a markdown::HeadingLevel,
        text: &'a markdown::Text,
        index: usize,
    ) -> Element<'a, Message> {
        let weight = if cfg!(windows) && self.locale == Locale::ZhCn {
            iced::font::Weight::Bold
        } else {
            iced::font::Weight::Semibold
        };
        settings.style.font = font::weight(settings.style.font, weight);
        let spans = text.spans(settings.style);
        let has_links = spans.iter().any(|span| span.link.is_some());
        let size = match level {
            markdown::HeadingLevel::H1 => settings.h1_size,
            markdown::HeadingLevel::H2 => settings.h2_size,
            markdown::HeadingLevel::H3 => settings.h3_size,
            markdown::HeadingLevel::H4 => settings.h4_size,
            markdown::HeadingLevel::H5 => settings.h5_size,
            markdown::HeadingLevel::H6 => settings.h6_size,
        };
        let title = rich_text(spans.clone())
            .size(size)
            .on_link_click(std::convert::identity);
        let title = self.selection.rich(
            spans,
            size,
            Default::default(),
            Default::default(),
            self.links(title.into(), has_links),
        );
        container(title)
            .padding(iced::Padding::ZERO.top(if index > 0 {
                settings.text_size.0 / 2.0
            } else {
                0.0
            }))
            .into()
    }

    fn code_block(
        &self,
        _: markdown::Settings,
        language: Option<&'a str>,
        code: &'a str,
        _: &'a [markdown::Text],
    ) -> Element<'a, Message> {
        let mut hasher = DefaultHasher::new();
        code.hash(&mut hasher);
        let key = CodeKey {
            message: self.message,
            code: hasher.finish(),
        };
        let wrap = self.wrap_code ^ self.wrap_overrides.contains(&key);
        let mut parts = language.unwrap_or("").splitn(2, char::is_whitespace);
        let syntax = parts.next().unwrap_or_default();
        let label = parts
            .next()
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .unwrap_or(if syntax.is_empty() { "text" } else { syntax });
        let block = code_block(code)
            .language(syntax)
            .size(Size::Sm)
            .wrap(wrap)
            .max_height(420.0);
        let copy_text = code.strip_suffix('\n').unwrap_or(code).to_owned();
        let header = row![
            lucide::CODE_2.sized(13).color(self.colors.faint),
            text(super::super::sidebar::short(label, 52))
                .size(TypeScale::CAPTION)
                .font(font::mono())
                .color(self.colors.muted),
            Space::new().width(Fill),
            style::icon_button(
                lucide::WRAP_TEXT,
                if wrap {
                    self.locale.transcript().disable_line_wrap
                } else {
                    self.locale.transcript().wrap_lines
                },
                if wrap {
                    ButtonStyle::Selected
                } else {
                    ButtonStyle::Quiet
                },
                Some(Message::WrapCode(key)),
            ),
            style::icon_button(
                lucide::COPY,
                self.locale.transcript().copy_output,
                ButtonStyle::Quiet,
                Some(Message::Copy(copy_text)),
            ),
        ]
        .align_y(Center)
        .spacing(6)
        .padding([5, 10]);
        let body = container(
            self.selection
                .code(code, shadcn_iced::style::text::XS, block.into()),
        )
        .padding(Padding::new(6.0).top(6.0))
        .width(Fill)
        .style({
            let fill = self.colors.surface_subtle;
            move |_| container::Style {
                background: Some(fill.into()),
                ..Default::default()
            }
        });
        style::bordered_surface(
            column![
                header,
                style::hairline_h(self.colors.border_subtle, 0.0),
                body,
            ]
            .width(Fill),
            self.colors.surface,
            self.colors.border_subtle,
            Radius::LG,
        )
        .clip(true)
        .width(Fill)
        .into()
    }

    fn image(
        &self,
        settings: markdown::Settings,
        url: &'a markdown::Uri,
        title: &'a str,
        alt: &markdown::Text,
    ) -> Element<'a, Message> {
        let spans = alt.spans(settings.style);
        let alt = spans
            .iter()
            .map(|span| span.text.as_ref())
            .collect::<String>();
        let title = if !title.trim().is_empty() {
            title.to_owned()
        } else if !alt.trim().is_empty() {
            alt
        } else {
            media::image_name(url)
        };
        let mut items = self.gallery_items.borrow_mut();
        let inspect = Message::InlineImage(items.len());
        items.push(gallery::Item {
            name: title.clone(),
            source: gallery::Source::Markdown(url.clone()),
        });
        let tt = self.locale.transcript();
        let status = match self.images.get(url) {
            Some(media::ImageState::Ready(handle)) => {
                return gallery::thumbnail(media::picture(handle, 560.0, 360.0), inspect);
            }
            Some(media::ImageState::Failed(_)) => tt.image_unavailable,
            _ => tt.loading_image,
        };
        style::control_with(
            row![
                lucide::IMAGE.sized(14),
                iced::widget::text(format!("{title} · {status}")).size(settings.text_size)
            ]
            .align_y(iced::Center)
            .spacing(7),
            ButtonStyle::Quiet,
        )
        .on_press(inspect)
        .into()
    }

    fn table(
        &self,
        settings: markdown::Settings,
        columns: &'a [markdown::Column],
        rows: &'a [markdown::Row],
    ) -> Element<'a, Message> {
        let cell_viewer = Self {
            in_table: true,
            selection: self.selection.clone(),
            gallery_items: self.gallery_items.clone(),
            ..*self
        };
        let cell_spacing = (settings.text_size.0 * 1.15).max(14.0);
        let cell_size = (settings.text_size.0 - 0.5).max(10.0);
        let cell_settings = markdown::Settings {
            text_size: Pixels(cell_size),
            spacing: Pixels(cell_spacing),
            ..settings
        };
        let header_height = (cell_size * LINE_HEIGHT + cell_spacing).round();
        let table = Element::new(TableHeaderBackdrop {
            content: markdown::table(&cell_viewer, cell_settings, columns, rows),
            header_height,
            fill: self.colors.surface_subtle,
            divider: self.colors.border_subtle,
        });
        style::bordered_surface(
            table,
            self.colors.surface,
            self.colors.border_subtle,
            Radius::LG,
        )
        .clip(true)
        .width(Fill)
        .into()
    }
}

struct TableHeaderBackdrop<'a> {
    content: Element<'a, Message>,
    header_height: f32,
    fill: Color,
    divider: Color,
}

impl Widget<Message, Theme, Renderer> for TableHeaderBackdrop<'_> {
    fn size(&self) -> iced::Size<Length> {
        iced::Size::new(Fill, self.content.as_widget().size().height)
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let child_node = if let Some(child_tree) = tree.children.first_mut() {
            self.content
                .as_widget_mut()
                .layout(child_tree, renderer, limits)
        } else {
            layout::Node::new(limits.min())
        };
        let size = limits.resolve(Fill, Length::Shrink, child_node.size());
        layout::Node::with_children(size, vec![child_node])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some((child_tree, child_layout)) =
            tree.children.first_mut().zip(layout.children().next())
        {
            self.content
                .as_widget_mut()
                .operate(child_tree, child_layout, renderer, operation);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if let Some((child_tree, child_layout)) =
            tree.children.first_mut().zip(layout.children().next())
        {
            self.content.as_widget_mut().update(
                child_tree,
                event,
                child_layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        tree.children.first().zip(layout.children().next()).map_or(
            mouse::Interaction::None,
            |(child_tree, child_layout)| {
                self.content.as_widget().mouse_interaction(
                    child_tree,
                    child_layout,
                    cursor,
                    viewport,
                    renderer,
                )
            },
        )
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: iced::Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let (child_tree, child_layout) = tree.children.first_mut().zip(layout.children().next())?;
        self.content.as_widget_mut().overlay(
            child_tree,
            child_layout,
            renderer,
            viewport,
            translation,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if bounds.intersects(viewport) {
            let header_h = self.header_height.min(bounds.height);
            renderer.fill_quad(
                renderer::Quad {
                    bounds: Rectangle {
                        x: bounds.x,
                        y: bounds.y,
                        width: bounds.width,
                        height: header_h,
                    },
                    ..renderer::Quad::default()
                },
                self.fill,
            );
            if bounds.height > header_h {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle {
                            x: bounds.x,
                            y: bounds.y + header_h,
                            width: bounds.width,
                            height: 1.0,
                        },
                        ..renderer::Quad::default()
                    },
                    self.divider,
                );
            }
        }
        if let Some((child_tree, child_layout)) =
            tree.children.first().zip(layout.children().next())
        {
            self.content.as_widget().draw(
                child_tree,
                renderer,
                theme,
                style,
                child_layout,
                cursor,
                viewport,
            );
        }
    }
}
