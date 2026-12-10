use std::path::{Path, PathBuf};

use ice_code_server::local::Session;
use iced::{
    Center, Element, Fill, Task,
    widget::{Space, column, container, row, text},
};
use shadcn_iced::{
    button::Size as ButtonSize, icon::lucide, input::input, primitive::Pressable,
    sidebar::button_style,
};
use t3coder_core::{
    orchestration::Project,
    workspace::{self, DirectoryListing},
};
use uuid::Uuid;

use crate::app::{
    backend,
    i18n::Locale,
    scrolling,
    style::{self, ButtonStyle, Colors, Radius, ShadowLevel, TypeScale},
};

#[derive(Clone, Debug)]
pub(in crate::app) enum Message {
    Source(Source),
    Edit(String),
    Name(String),
    Remote(String),
    Browse,
    Enter(PathBuf),
    Listed {
        request: String,
        result: Result<DirectoryListing, String>,
    },
    Prepared {
        request: Uuid,
        result: Result<Box<Project>, String>,
    },
    Open,
    Cancel,
}

pub(super) enum Action {
    None,
    Task(Task<Message>),
    Open(PathBuf),
    Prepared(Box<Project>),
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Source {
    Local,
    New,
    Clone,
}

impl Source {
    const ALL: [Self; 3] = [Self::Local, Self::New, Self::Clone];

    fn label(self, locale: Locale) -> &'static str {
        let pt = locale.panels();
        match self {
            Self::Local => pt.picker_local_folder,
            Self::New => pt.picker_new_project,
            Self::Clone => pt.picker_repo_url,
        }
    }

    fn submit_label(self, locale: Locale) -> &'static str {
        let pt = locale.panels();
        match self {
            Self::Local => pt.picker_use_folder,
            Self::New => pt.picker_create_project,
            Self::Clone => pt.picker_clone_repo,
        }
    }
}

enum PickerError {
    ServiceUnavailable,
    Raw(String),
}

impl PickerError {
    fn message(&self, locale: Locale) -> &str {
        match self {
            Self::ServiceUnavailable => locale.panels().picker_service_unavailable,
            Self::Raw(error) => error,
        }
    }
}

pub(super) struct Picker {
    source: Source,
    input: String,
    name: String,
    remote: String,
    cwd: PathBuf,
    server: Option<crate::app::settings::providers::remote::Remote>,
    listing: Option<DirectoryListing>,
    error: Option<PickerError>,
    preparing: Option<Uuid>,
}

impl Picker {
    pub(super) fn new(path: &Path, cwd: PathBuf) -> (Self, Task<Message>) {
        Self::from_input(directory_input(path), cwd, None)
    }

    pub(super) fn remote(
        server: crate::app::settings::providers::remote::Remote,
    ) -> (Self, Task<Message>) {
        Self::from_input(".".into(), PathBuf::new(), Some(server))
    }

    fn from_input(
        input: String,
        cwd: PathBuf,
        server: Option<crate::app::settings::providers::remote::Remote>,
    ) -> (Self, Task<Message>) {
        let state = Self {
            source: Source::Local,
            input,
            server,
            name: String::new(),
            remote: String::new(),
            cwd,
            listing: None,
            error: None,
            preparing: None,
        };
        let task = state.browse();
        (state, task)
    }

    fn browse(&self) -> Task<Message> {
        let request = self.input.clone();
        let (path, cwd) = (request.clone(), self.cwd.clone());
        if let Some(remote) = self.server.clone() {
            return Task::perform(
                async move { remote.browse(&path).await.map_err(|e| e.to_string()) },
                move |result| Message::Listed { request, result },
            );
        }
        Task::perform(
            backend::blocking(move || workspace::browse(&path, &cwd)),
            move |result| Message::Listed { request, result },
        )
    }

    fn ready(&self) -> bool {
        !self.input.trim().is_empty()
            && (self.source == Source::Local || !self.name.trim().is_empty())
            && (self.source != Source::Clone || !self.remote.trim().is_empty())
    }

    fn prepare(&mut self, session: Option<&Session>) -> Action {
        let Some(session) = session.cloned() else {
            self.error = Some(PickerError::ServiceUnavailable);
            return Action::None;
        };
        let parent = PathBuf::from(self.input.trim());
        let name = self.name.trim().to_owned();
        let remote = (self.source == Source::Clone).then(|| self.remote.trim().to_owned());
        let cwd = self.cwd.clone();
        let request = Uuid::new_v4();
        self.error = None;
        self.preparing = Some(request);
        Action::Task(Task::perform(
            backend::blocking(move || {
                session
                    .create_git_project(&parent, &cwd, &name, remote.as_deref())
                    .map(Box::new)
            }),
            move |result| Message::Prepared { request, result },
        ))
    }

    pub(super) fn update(&mut self, message: Message, session: Option<&Session>) -> Action {
        match message {
            Message::Prepared { request, result } => {
                if self.preparing == Some(request) {
                    self.preparing = None;
                    match result {
                        Ok(project) => return Action::Prepared(project),
                        Err(error) => self.error = Some(PickerError::Raw(error)),
                    }
                }
            }
            _ if self.preparing.is_some() => {}
            Message::Source(source) => {
                self.source = source;
                self.error = None;
            }
            Message::Edit(input) => {
                self.input = input;
                self.listing = None;
                self.error = None;
            }
            Message::Name(name) => {
                self.name = name;
                self.error = None;
            }
            Message::Remote(remote) => {
                self.remote = remote;
                self.error = None;
            }
            Message::Browse => return Action::Task(self.browse()),
            Message::Enter(path) => {
                self.input = if self.server.is_some() {
                    format!("{}/", path.to_string_lossy().trim_end_matches(['/', '\\']))
                } else {
                    directory_input(&path)
                };
                self.listing = None;
                self.error = None;
                return Action::Task(self.browse());
            }
            Message::Listed { request, result } if request == self.input => match result {
                Ok(listing) => {
                    self.listing = Some(listing);
                    self.error = None;
                }
                Err(error) => {
                    self.listing = None;
                    self.error = Some(PickerError::Raw(error));
                }
            },
            Message::Listed { .. } => {}
            Message::Open if self.ready() => {
                if let Some(remote) = self.server.clone() {
                    let request = Uuid::new_v4();
                    let path = self.input.trim().to_owned();
                    self.preparing = Some(request);
                    return Action::Task(Task::perform(
                        async move {
                            remote
                                .open_project(&path)
                                .await
                                .map(Box::new)
                                .map_err(|e| e.to_string())
                        },
                        move |result| Message::Prepared { request, result },
                    ));
                }
                if self.source == Source::Local {
                    return Action::Open(PathBuf::from(self.input.trim()));
                }
                return self.prepare(session);
            }
            Message::Open => {}
            Message::Cancel => return Action::Cancel,
        }
        Action::None
    }

    pub(super) fn view(&self, locale: Locale, cs: Colors) -> Element<'_, Message> {
        let pt = locale.panels();
        let busy = self.preparing.is_some();
        let sources_row = Source::ALL
            .into_iter()
            .filter(|source| self.server.is_none() || *source == Source::Local)
            .fold(row![].spacing(2), |row, source| {
                let selected = self.source == source;
                let variant = if selected {
                    ButtonStyle::Selected
                } else {
                    ButtonStyle::Quiet
                };
                row.push(
                    style::control(
                        if self.server.is_some() {
                            pt.picker_remote_folder
                        } else {
                            source.label(locale)
                        },
                        variant,
                    )
                    .size(ButtonSize::Sm)
                    .text_size(TypeScale::UI)
                    .on_press_maybe((!busy).then_some(Message::Source(source))),
                )
            });
        let sources =
            style::bordered_surface(sources_row, cs.surface_subtle, cs.border_subtle, Radius::MD)
                .padding(3);
        let directory_label = if self.source == Source::Local {
            pt.picker_directory_path
        } else {
            pt.picker_parent_folder
        };
        let mut directory = input(directory_label, &self.input)
            .invalid(self.error.is_some() && self.source == Source::Local)
            .text_size(TypeScale::UI)
            .width(Fill);
        if !busy {
            directory = directory.on_input(Message::Edit).on_submit(Message::Browse);
        }
        let path = row![
            (self.source != Source::Local)
                .then(|| text(directory_label).size(TypeScale::UI).color(cs.muted)),
            directory,
            style::control(locale.common().browse, ButtonStyle::Quiet)
                .size(ButtonSize::Sm)
                .on_press_maybe((!busy).then_some(Message::Browse)),
        ]
        .spacing(8)
        .align_y(Center);
        let mut list = column![].spacing(2);
        if let Some(listing) = &self.listing {
            if let Some(parent) = listing.parent.parent() {
                list = list.push(folder_row(
                    pt.picker_up_parent_folder,
                    parent,
                    true,
                    busy,
                    cs,
                ));
            }
            for directory in &listing.directories {
                let name = directory
                    .file_name()
                    .unwrap_or(directory.as_os_str())
                    .to_string_lossy()
                    .into_owned();
                list = list.push(folder_row(name, directory, false, busy, cs));
            }
        }
        let mut body = column![sources].spacing(12);
        if self.source == Source::Clone {
            let mut remote = input(pt.picker_git_repo_url, &self.remote).text_size(TypeScale::UI);
            if !busy {
                remote = remote.on_input(Message::Remote);
            }
            body = body.push(remote);
        }
        if self.source != Source::Local {
            let label = if self.source == Source::New {
                pt.picker_project_name
            } else {
                pt.picker_new_folder_name
            };
            let mut name = input(label, &self.name).text_size(TypeScale::UI);
            if !busy {
                name = name.on_input(Message::Name);
            }
            body = body.push(name);
        }
        body = body.push(path);
        if let Some(error) = &self.error {
            body = body.push(
                style::bordered_surface(
                    row![
                        lucide::CIRCLE_ALERT.sized(14).color(cs.danger),
                        text(error.message(locale))
                            .size(TypeScale::UI)
                            .color(cs.danger),
                    ]
                    .spacing(7)
                    .align_y(Center),
                    cs.danger.scale_alpha(0.08),
                    cs.danger.scale_alpha(0.24),
                    Radius::MD,
                )
                .padding([7, 10])
                .width(Fill),
            );
        }
        let list_well = style::bordered_surface(
            scrolling::vertical(list.padding(4), |scroll| scroll.height(Fill)),
            cs.surface_subtle,
            cs.border_subtle,
            Radius::LG,
        )
        .width(Fill)
        .height(Fill);
        let label = match (busy, self.source) {
            (true, Source::Clone) => pt.picker_cloning,
            (true, _) => pt.picker_creating,
            (false, source) => source.submit_label(locale),
        };
        let header = row![
            text(locale.workbench().add_project)
                .size(TypeScale::SUBTITLE)
                .font(shadcn_iced::font::semibold())
                .color(cs.text),
            Space::new().width(Fill),
            style::control(locale.common().cancel, ButtonStyle::Quiet)
                .size(ButtonSize::Sm)
                .on_press_maybe((!busy).then_some(Message::Cancel)),
        ]
        .align_y(Center)
        .padding([14, 18]);
        let open = style::control(label, ButtonStyle::Primary)
            .size(ButtonSize::Sm)
            .padding_x(14.0)
            .on_press_maybe((!busy && self.ready()).then_some(Message::Open));
        let footer = row![Space::new().width(Fill), open]
            .align_y(Center)
            .padding([12, 18]);
        let panel = style::elevated_surface(
            column![
                header,
                style::hairline_h(cs.border_subtle, 0.0),
                container(body.push(list_well))
                    .padding([14, 18])
                    .width(Fill)
                    .height(Fill),
                style::hairline_h(cs.border_subtle, 0.0),
                footer,
            ]
            .width(Fill)
            .height(Fill),
            cs.surface,
            cs.border,
            Radius::XL,
            ShadowLevel::Subtle,
            cs.dark,
        )
        .width(Fill)
        .height(Fill);
        container(container(panel).max_width(640))
            .padding(28)
            .center_x(Fill)
            .height(Fill)
            .into()
    }
}

fn folder_row(
    label: impl Into<String>,
    path: &Path,
    is_parent: bool,
    busy: bool,
    cs: Colors,
) -> Element<'static, Message> {
    let icon = if is_parent {
        lucide::CORNER_LEFT_UP
    } else {
        lucide::FOLDER
    };
    let content = row![
        icon.sized(14).color(cs.muted),
        text(label.into())
            .size(TypeScale::UI)
            .color(if is_parent { cs.muted } else { cs.text })
            .width(Fill),
    ]
    .align_y(Center)
    .spacing(8);
    Pressable::new(content)
        .width(Fill)
        .padding([7, 10])
        .disabled(busy)
        .focusable(!busy)
        .style(|theme, status| button_style(theme, status, false))
        .on_press_maybe((!busy).then(|| Message::Enter(path.to_owned())))
        .into()
}

fn directory_input(path: &Path) -> String {
    let mut path = path.to_string_lossy().into_owned();
    if !path.ends_with(std::path::MAIN_SEPARATOR) {
        path.push(std::path::MAIN_SEPARATOR);
    }
    path
}
