#![cfg(feature = "svg")]

use std::collections::HashSet;

use neuma::{Chant, SvgOptions};

// The XML subset written by neuma uses ASCII names and only predefined entities.
// No declarations, comments, CDATA, DTDs or numeric character references.
fn name<'a>(input: &mut &'a str) -> Option<&'a str> {
    let first = input.as_bytes().first()?;
    if !first.is_ascii_alphabetic() && *first != b'_' {
        return None;
    }
    let end = input
        .find(|c: char| !c.is_ascii_alphanumeric() && !"-_.".contains(c))
        .unwrap_or(input.len());
    let (name, rest) = input.split_at(end);
    *input = rest;
    Some(name)
}

fn escaped(s: &str) -> bool {
    !s.contains('<')
        && s.split('&').skip(1).all(|tail| {
            ["amp;", "lt;", "gt;", "quot;", "apos;"]
                .iter()
                .any(|entity| tail.starts_with(entity))
        })
}

fn space(s: &str) -> &str {
    s.trim_start_matches([' ', '\r', '\n', '\t'])
}

fn svg(doc: &str) -> Option<()> {
    let mut xml = doc.trim_end_matches([' ', '\r', '\n', '\t']);
    if xml
        .chars()
        .any(|c| matches!(c, '\0'..='\x08' | '\x0b' | '\x0c' | '\x0e'..='\x1f' | '\u{fffe}' | '\u{ffff}'))
    {
        return None;
    }
    let mut stack = Vec::new();
    let mut ids = HashSet::new();
    let mut references = Vec::new();
    let mut root = false;
    while !xml.is_empty() {
        let (text, tag) = xml.split_once('<')?;
        if !escaped(text) || text.contains("]]>") || (stack.is_empty() && !space(text).is_empty()) {
            return None;
        }
        if let Some(mut closing) = tag.strip_prefix('/') {
            if stack.pop()? != name(&mut closing)? {
                return None;
            }
            xml = space(closing).strip_prefix('>')?;
            continue;
        }
        xml = tag;
        let element = name(&mut xml)?;
        if stack.is_empty() {
            if root || element != "svg" {
                return None;
            }
            root = true;
        }
        let mut attrs = HashSet::new();
        let mut href = None;
        loop {
            let next = space(xml);
            if let Some(rest) = next.strip_prefix("/>") {
                xml = rest;
                break;
            }
            if let Some(rest) = next.strip_prefix('>') {
                stack.push(element);
                xml = rest;
                break;
            }
            if next.len() == xml.len() {
                return None; // Attributes must be separated by whitespace.
            }
            xml = next;
            let key = name(&mut xml)?;
            let quoted = space(space(xml).strip_prefix('=')?);
            let quote = quoted.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            let (value, rest) = quoted[1..].split_once(quote)?;
            if !attrs.insert(key) || !escaped(value) {
                return None;
            }
            match key {
                "id" if value.is_empty() || !ids.insert(value) => return None,
                "href" => href = Some(value),
                _ => {}
            }
            xml = rest;
        }
        if element == "use" {
            references.push(href?.strip_prefix('#')?);
        }
    }
    (root && stack.is_empty() && references.iter().all(|id| ids.contains(id))).then_some(())
}

#[test]
fn rejects_broken_xml_and_unresolved_uses() {
    svg("<svg><use href='#g'/><path id='g'/></svg>").unwrap();
    for bad in [
        "",
        "<svg>",
        "<svg/><svg/>",
        "<svg><g></svg></g>",
        "<svg x=1/>",
        "<svg x='1'y='2'/>",
        "<svg x='1' x='2'/>",
        "<svg x='<'/>",
        "<svg>&bad;</svg>",
        "<svg>\0</svg>",
        "<svg>\u{ffff}</svg>",
        "<svg><use/></svg>",
        "<svg><path id='g'/><g id='g'/></svg>",
        "<svg><use href='#g'/></svg>",
    ] {
        assert!(svg(bad).is_none(), "{bad:?}");
    }
}

#[test]
fn whole_display_and_reused_parts_are_complete_svg_documents() {
    for opts in [
        SvgOptions::default(),
        SvgOptions::default().with_decorative(true),
        SvgOptions::default().with_crisp_staff(true),
        SvgOptions::default().with_ids(true).with_style(false),
        SvgOptions::default()
            .with_ids(false)
            .with_prefix("a<&b")
            .with_font_family("face</style>&\u{ffff}"),
    ] {
        for src in [
            "",
            "(c4) A~b<alt><i>1 & 2</i></alt>(gx?g@h) (c3) c(gO) (::)",
            "(c4) A(g) <i>\"&\0\u{ffff}é</i>(h) (::)",
            include_str!("corpus/psalm-134.gabc"),
        ] {
            let mut chant = Chant::new(src);
            let previous = chant.layout(220.0).svg_parts_with(&opts);
            if !src.is_empty() {
                chant.update(&format!("{src} (z) More(ixih) (::)"));
            }
            let layout = chant.layout(220.0);
            let parts = layout.svg_parts_reusing(&previous, &opts);
            if previous.lines.len() > 1 {
                assert!(parts.lines.iter().any(|l| l.reused_from.is_some()));
            }
            for doc in [layout.svg_with(&opts), layout.display().svg_with(&opts), parts.to_svg()] {
                assert!(svg(&doc).is_some(), "invalid SVG for {opts:?}: {doc}");
            }
        }
    }
}
