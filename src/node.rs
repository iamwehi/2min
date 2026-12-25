//! The interface tree that Lua returns, and its rendering with iced.
use std::collections::HashMap;

use iced::widget::{column, container, image, mouse_area, row, scrollable, space, text, text_input};
use iced::{Alignment, Background, Border, Color, Element, Font, Length, Padding, font};
use serde::Deserialize;

pub const INPUT: &str = "2min-input";
pub const TRANSCRIPT: &str = "2min-transcript";
const MAX_NODES: usize = 4000;
const MAX_DEPTH: usize = 48;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Column,
    Row,
    Box,
    Text,
    Input,
    Icon,
    Space,
    Scroll,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(try_from = "String")]
pub struct Hex(pub Color);

impl TryFrom<String> for Hex {
    type Error = String;
    fn try_from(value: String) -> Result<Self, String> {
        let bad = || format!("invalid color {value:?}, expected #rgb, #rrggbb or #rrggbbaa");
        let digits = value.strip_prefix('#').ok_or_else(bad)?;
        if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad());
        }
        let full = match digits.len() {
            3 => digits.chars().flat_map(|c| [c, c]).collect::<String>() + "ff",
            6 => format!("{digits}ff"),
            8 => digits.to_owned(),
            _ => return Err(bad()),
        };
        let n = u32::from_str_radix(&full, 16).map_err(|_| bad())?;
        let [r, g, b, a] = n.to_be_bytes();
        Ok(Self(Color::from_rgba8(r, g, b, f32::from(a) / 255.0)))
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Word {
    Fill,
    Shrink,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(untagged)]
pub enum Size {
    Fixed(f32),
    Word(Word),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Pad {
    All(f32),
    Sides(Vec<f32>),
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Start,
    Center,
    End,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Weight {
    Normal,
    Medium,
    Semibold,
    Bold,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Family {
    Sans,
    Serif,
    Mono,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Line {
    pub color: Hex,
    #[serde(default = "one")]
    pub width: f32,
}

fn one() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Press {
    Run(usize),
    Query(String),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    #[serde(rename = "type")]
    pub kind: Kind,
    #[serde(default)]
    pub children: Vec<Node>,
    pub text: Option<String>,
    pub placeholder: Option<String>,
    pub src: Option<String>,
    pub size: Option<f32>,
    pub weight: Option<Weight>,
    pub font: Option<Family>,
    pub color: Option<Hex>,
    pub muted: Option<Hex>,
    pub accent: Option<Hex>,
    pub wrap: Option<bool>,
    pub width: Option<Size>,
    pub height: Option<Size>,
    pub max_width: Option<f32>,
    pub max_height: Option<f32>,
    pub padding: Option<Pad>,
    pub gap: Option<f32>,
    pub align: Option<Align>,
    pub bg: Option<Hex>,
    pub radius: Option<f32>,
    pub border: Option<Line>,
    pub on_press: Option<Press>,
    pub anchor: Option<Align>,
}

impl Node {
    /// The least that still lets someone type @undo.
    pub fn blank_input() -> Self {
        serde_json::from_str(r#"{"type":"input","padding":16}"#).expect("a valid node")
    }

    /// Rejects trees that would leave the launcher unusable or make iced misbehave.
    pub fn check(&self) -> Result<(), String> {
        let (mut nodes, mut inputs) = (0, 0);
        self.walk(0, &mut nodes, &mut inputs)?;
        if inputs != 1 {
            return Err(format!("the view must contain exactly one ui.input, found {inputs}"));
        }
        Ok(())
    }

    fn walk(&self, depth: usize, nodes: &mut usize, inputs: &mut usize) -> Result<(), String> {
        *nodes += 1;
        *inputs += usize::from(self.kind == Kind::Input);
        if *nodes > MAX_NODES || depth > MAX_DEPTH {
            return Err("the view is too large or too deeply nested".into());
        }
        let fixed = |size: Option<Size>| match size {
            Some(Size::Fixed(n)) => Some(n),
            _ => None,
        };
        let sides: &[f32] = match &self.padding {
            Some(Pad::All(n)) => std::slice::from_ref(n),
            Some(Pad::Sides(sides)) if matches!(sides.len(), 1 | 2 | 4) => sides,
            Some(Pad::Sides(_)) => return Err("padding takes 1, 2 or 4 numbers".into()),
            None => &[],
        };
        let numbers = [
            self.size,
            self.gap,
            self.radius,
            self.max_width,
            self.max_height,
            fixed(self.width),
            fixed(self.height),
            self.border.as_ref().map(|b| b.width),
        ];
        if numbers.into_iter().flatten().chain(sides.iter().copied()).any(|n| !(0.0..=4000.0).contains(&n)) {
            return Err("sizes must be between 0 and 4000".into());
        }
        if matches!(self.kind, Kind::Text | Kind::Input) && self.size.is_some_and(|n| !(4.0..=200.0).contains(&n)) {
            return Err("text size must be between 4 and 200".into());
        }
        match self.kind {
            Kind::Box | Kind::Scroll if self.children.len() > 1 => {
                return Err(format!("{:?} takes one child, wrap them in a column or row", self.kind));
            }
            Kind::Text | Kind::Input | Kind::Icon | Kind::Space if !self.children.is_empty() => {
                return Err(format!("{:?} takes no children", self.kind));
            }
            kind if self.anchor.is_some() && kind != Kind::Scroll => {
                return Err("only ui.scroll takes an anchor".into());
            }
            Kind::Input if self.on_press.is_some() => return Err("ui.input takes no on_press".into()),
            _ => {}
        }
        self.children.iter().try_for_each(|child| child.walk(depth + 1, nodes, inputs))
    }

    pub fn icons<'a>(&'a self, into: &mut Vec<&'a str>) {
        if self.kind == Kind::Icon {
            into.extend(self.src.as_deref());
        }
        self.children.iter().for_each(|child| child.icons(into));
    }
}

#[derive(Debug, Clone)]
pub enum Action {
    Query(String),
    Press(Press),
}

pub struct Context<'a> {
    pub query: &'a str,
    pub icons: &'a HashMap<String, Option<image::Handle>>,
}

fn length(size: Option<Size>, default: Length, fill: bool) -> Length {
    match size {
        Some(Size::Fixed(n)) => Length::Fixed(n),
        Some(Size::Word(Word::Fill)) if fill => Length::Fill,
        Some(Size::Word(_)) => Length::Shrink,
        None => default,
    }
}

fn padding(pad: Option<&Pad>) -> Padding {
    match pad {
        None => Padding::ZERO,
        Some(Pad::All(n)) => Padding::new(*n),
        Some(Pad::Sides(s)) => match s[..] {
            [v, h] => Padding { top: v, right: h, bottom: v, left: h },
            [top, right, bottom, left] => Padding { top, right, bottom, left },
            _ => Padding::new(s.first().copied().unwrap_or_default()),
        },
    }
}

fn typeface(node: &Node) -> Font {
    Font {
        weight: match node.weight {
            None | Some(Weight::Normal) => font::Weight::Normal,
            Some(Weight::Medium) => font::Weight::Medium,
            Some(Weight::Semibold) => font::Weight::Semibold,
            Some(Weight::Bold) => font::Weight::Bold,
        },
        ..match node.font {
            None | Some(Family::Sans) => crate::SANS,
            Some(Family::Serif) => Font::with_name("New York"),
            Some(Family::Mono) => Font::with_name("Menlo"),
        }
    }
}

/// `bounded` is true under a node of fixed height. Elsewhere "fill" has no height to fill, because
/// the panel takes the height of its content.
pub fn render<'a>(node: &'a Node, cx: &Context<'a>, bounded: bool) -> Element<'a, Action> {
    let inside = matches!(node.height, Some(Size::Fixed(_)))
        || (bounded && matches!(node.height, Some(Size::Word(Word::Fill))));
    let align = match node.align {
        None | Some(Align::Start) => Alignment::Start,
        Some(Align::Center) => Alignment::Center,
        Some(Align::End) => Alignment::End,
    };
    let width = length(node.width, Length::Shrink, true);
    let height = length(node.height, Length::Shrink, bounded);
    // The frame below carries the size; content fills it along each axis that has one.
    let within = |outer: Length| if outer == Length::Shrink { Length::Shrink } else { Length::Fill };
    let children = |bounded| node.children.iter().map(move |child| render(child, cx, bounded));

    let content: Element<'a, Action> = match node.kind {
        Kind::Column => column(children(inside))
            .spacing(node.gap.unwrap_or(0.0))
            .align_x(align)
            .width(within(width))
            .height(within(height))
            .into(),
        Kind::Row => row(children(inside))
            .spacing(node.gap.unwrap_or(0.0))
            .align_y(align)
            .width(within(width))
            .height(within(height))
            .into(),
        Kind::Box => children(inside).next().unwrap_or_else(|| space().into()),
        Kind::Space => space().into(),
        Kind::Scroll => {
            let content = scrollable(children(false).next().unwrap_or_else(|| space().into())).width(within(width));
            match node.anchor {
                // Opens at its end and stays there as content is added.
                Some(Align::End) => content
                    .id(TRANSCRIPT)
                    .direction(scrollable::Direction::Vertical(
                        scrollable::Scrollbar::hidden().anchor(scrollable::Anchor::End),
                    ))
                    .into(),
                _ => content.into(),
            }
        }
        Kind::Text => {
            let label = text(node.text.as_deref().unwrap_or_default())
                .size(node.size.unwrap_or(14.0))
                .font(typeface(node))
                .width(within(width))
                .color_maybe(node.color.map(|c| c.0));
            if node.wrap == Some(false) {
                label
                    .wrapping(text::Wrapping::None)
                    .ellipsis_or_clip()
            } else {
                label.wrapping(text::Wrapping::WordOrGlyph).into()
            }
        }
        Kind::Input => {
            let value = node.color.map_or(Color::WHITE, |c| c.0);
            let muted = node.muted.map_or(Color { a: value.a * 0.5, ..value }, |c| c.0);
            let accent = node.accent.map_or(Color::from_rgb8(10, 132, 255), |c| c.0);
            text_input(node.placeholder.as_deref().unwrap_or_default(), cx.query)
                .id(INPUT)
                .on_input(Action::Query)
                .size(node.size.unwrap_or(22.0))
                .font(typeface(node))
                .padding(0)
                .width(if node.width.is_some() { within(width) } else { Length::Fill })
                .style(move |_, _| text_input::Style {
                    background: Background::Color(Color::TRANSPARENT),
                    border: Border::default(),
                    icon: muted,
                    placeholder: muted,
                    value,
                    selection: Color { a: 0.4, ..accent },
                })
                .into()
        }
        Kind::Icon => {
            let side = node.size.unwrap_or(32.0);
            match node.src.as_ref().and_then(|src| cx.icons.get(src)).and_then(Option::as_ref) {
                Some(handle) => image(handle.clone()).width(side).height(side).into(),
                None => space().width(side).height(side).into(),
            }
        }
    };

    let mut frame = container(content)
        .padding(padding(node.padding.as_ref()))
        .width(if node.kind == Kind::Input && node.width.is_none() { Length::Fill } else { width })
        .height(height)
        .clip(node.wrap == Some(false));
    if let Some(n) = node.max_width {
        frame = frame.max_width(n);
    }
    if let Some(n) = node.max_height {
        frame = frame.max_height(n);
    }
    if node.kind == Kind::Box {
        frame = frame.align_x(align).align_y(align);
    }
    let border = Border {
        radius: node.radius.unwrap_or(0.0).into(),
        width: node.border.as_ref().map_or(0.0, |b| b.width),
        color: node.border.as_ref().map_or(Color::TRANSPARENT, |b| b.color.0),
    };
    let background = node.bg.map(|c| Background::Color(c.0));
    let frame = frame.style(move |_| container::Style { background, border, ..Default::default() });
    match &node.on_press {
        Some(press) => mouse_area(frame)
            .on_press(Action::Press(press.clone()))
            .interaction(iced::mouse::Interaction::Pointer)
            .into(),
        None => frame.into(),
    }
}

trait Clip<'a> {
    fn ellipsis_or_clip(self) -> Element<'a, Action>;
}

impl<'a> Clip<'a> for iced::widget::Text<'a> {
    fn ellipsis_or_clip(self) -> Element<'a, Action> {
        container(self).clip(true).into()
    }
}
