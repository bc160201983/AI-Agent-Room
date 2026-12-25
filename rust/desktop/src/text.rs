//! Answers, formatted. What an agent writes never loads a picture from the web and never runs anything.

use crate::pictures::{is_picture, link_address};
use crate::theme::*;
use crate::window::RoomWindow;
use gpui_kit::base::text::CodeBlock;
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::*;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

/// Prepares an answer for the window. Pictures become links, so a model that mentions one can't make this computer
/// fetch it, and a picture that is only named by its path can be clicked too.
pub fn prepared(text: &str) -> String {
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    // What to put in place of which part.
    let mut changes: Vec<(Range<usize>, String)> = Vec::new();
    // Plain words, which the parser hands over in pieces.
    let mut words = 0..0;
    let (mut links, mut pictures, mut blocks) = (0, 0, 0);
    for (event, place) in Parser::new_ext(text, options).into_offset_iter() {
        if let Event::Text(_) = event
            && links + pictures + blocks == 0
        {
            // A backslash before a sign belongs to a Windows path, and the parser leaves it out.
            if words.end <= place.start && matches!(&text[words.end..place.start], "" | "\\") {
                words.end = place.end;
            } else {
                name_pictures(text, words, &mut changes);
                words = place;
            }
            continue;
        }
        name_pictures(text, std::mem::take(&mut words), &mut changes);
        match event {
            Event::Start(Tag::Link { .. }) => links += 1,
            Event::End(TagEnd::Link) => links -= 1,
            Event::Start(Tag::CodeBlock(_)) => blocks += 1,
            Event::End(TagEnd::CodeBlock) => blocks -= 1,
            Event::End(TagEnd::Image) => pictures -= 1,
            Event::Start(Tag::Image { .. }) => {
                pictures += 1;
                if pictures == 1 {
                    // Inside a link, the picture's text is the link.
                    let picture = &text[place.clone()];
                    let label = picture.strip_prefix("![").and_then(|rest| rest.split_once(']')).map_or("", |(label, _)| label);
                    let label = if label.is_empty() { "Image" } else { label };
                    let address = picture.split_once(']').map_or("", |(_, rest)| rest);
                    changes.push((place, if links > 0 { label.to_owned() } else { format!("[{label}]{address}") }));
                }
            }
            Event::Code(code) if links + pictures == 0 && is_picture(&code) => {
                let link = format!("[{}]({})", &text[place.clone()], link_address(&code));
                changes.push((place, link));
            }
            _ => {}
        }
    }
    name_pictures(text, words, &mut changes);
    let mut kept = String::with_capacity(text.len());
    let mut from = 0;
    for (place, new) in changes {
        kept += &text[from..place.start];
        kept += &new;
        from = place.end;
    }
    kept + &text[from..]
}

/// Makes links of the pictures that are named in plain words.
fn name_pictures(text: &str, words: Range<usize>, changes: &mut Vec<(Range<usize>, String)>) {
    let mut at = words.start;
    for piece in text[words].split_inclusive(char::is_whitespace) {
        let start = at;
        at += piece.len();
        let sign = |c: char| c.is_whitespace() || "()[],;:!'\"“”‘’".contains(c);
        let name = piece.trim_start_matches(sign);
        let start = start + piece.len() - name.len();
        let name = name.trim_end_matches(|c| sign(c) || c == '.');
        if is_picture(name) && (!name.contains("://") || name.starts_with("file:///")) {
            changes.push((start..start + name.len(), format!("[{name}]({})", link_address(name))));
        }
    }
}

pub fn answer(id: impl Into<ElementId>, text: SharedString, size: f32, cx: &Context<RoomWindow>) -> TextView {
    style(TextView::markdown(id, text), size, cx)
}

/// How an answer looks, and what its links do.
pub fn style(answer: TextView, size: f32, cx: &Context<RoomWindow>) -> TextView {
    let view = cx.weak_entity();
    let block = StyleRefinement::default().bg(c(WELL)).border_1().border_color(c(EDGE)).rounded(R_PART).px(px(12.)).py(px(8.)).text_size(SMALL).line_height(px(19.));
    let mut table = StyleRefinement::default().border_color(c(EDGE)).rounded(R_PART);
    table.overflow.x = Some(Overflow::Scroll);
    let style = TextViewStyle {
        highlight_theme: if dark() { HighlightTheme::default_dark() } else { HighlightTheme::default_light() },
        inline_code: HighlightStyle { background_color: Some(c(HOVER)), color: Some(c(TEXT)), ..Default::default() },
        is_dark: dark(),
        ..Default::default()
    }
    .paragraph_gap(rems(size * 0.76 / 16.0))
    .heading_font_size(move |level, _| px(size * [1.47, 1.32, 1.2, 1.13, 1.02, 1.02][usize::from(level.clamp(1, 6)) - 1]))
    .code_block(block)
    .table(table);
    answer
        .style(style)
        .selectable(true)
        .image_source(|_| ImageSource::from(|_: &mut Window, _: &mut App| Some(Err(ImageCacheError::Asset("Pictures aren’t loaded".into())))))
        .on_link_click(move |address, _, window, cx| {
            view.update(cx, |this, cx| this.follow(address, window, cx)).ok();
        })
        .code_block_actions(|block: &CodeBlock, _, _| Clipboard::new("copy-code").value(block.code()).tooltip("Copy code"))
        .text_size(px(size))
        .line_height(px((size * 1.6).round()))
        .text_color(c(BODY))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn never_shows_a_picture_from_the_web() {
        assert_eq!(prepared("a ![Chart](https://x.y/z.png) b"), "a [Chart](https://x.y/z.png) b");
        assert_eq!(prepared("![](https://x.y/z.png)"), "[Image](https://x.y/z.png)");
        assert_eq!(prepared("[![Chart](a.png)](https://x.y) é"), "[Chart](https://x.y) é");
        assert_eq!(prepared("![a](b)![c](d)"), "[a](b)[c](d)");
    }

    #[test]
    fn makes_named_pictures_clickable() {
        assert_eq!(prepared("See `runs/a/shots/f_1.png`."), "See [`runs/a/shots/f_1.png`](runs/a/shots/f_1.png).");
        assert_eq!(prepared("See (shots/a_b_c.png), then F:\\x\\_y\\b.PNG."), "See ([shots/a_b_c.png](shots/a_b_c.png)), then [F:\\x\\_y\\b.PNG](F:/x/_y/b.PNG).");
        assert_eq!(prepared("**é shots/a.png**\n| a |\n|-|\n| b.jpg |\n"), "**é [shots/a.png](shots/a.png)**\n| a |\n|-|\n| [b.jpg](b.jpg) |\n");
        assert_eq!(prepared("`C:/my shots/a.png`"), "[`C:/my shots/a.png`](C:/my%20shots/a.png)");
    }

    #[test]
    fn leaves_everything_else_alone() {
        for text in ["`![a](b)`\n\n```\n![a](b) shots/a.png\n```\n", "    shots/a.png\n", "[shots/a.png](b.md)", "[the shot](a.png)", "https://a.b/c.png", "`python a.py --out b.png`", "`*.png` and .png", "a.png.txt", "", "a\\_b é **c**"] {
            assert_eq!(prepared(text), text);
        }
    }
}
