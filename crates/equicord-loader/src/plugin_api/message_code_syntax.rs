//! Native palette proof for registerCodeSyntaxTheme. The markup block,
//! composer and text preview share the same syntax class resolver.

use std::collections::BTreeSet;

use iced_x86::{Code, Decoder, DecoderOptions, Mnemonic, Register};

use super::markup_code;
use crate::api::styles;
use crate::components::theme_engine;
use crate::patches::locate::functions_referencing;
use crate::utils::image::{Callees, Image};

const CLASSES: &[&str] = &[
    "addition",
    "builtin",
    "comment",
    "decorator",
    "deletion",
    "error",
    "escape",
    "keyword",
    "namespace",
    "number",
    "operator",
    "regexp",
    "string",
    "title",
    "variable",
];

#[test]
fn syntax_foregrounds_leave_body_text_and_backgrounds_alone_in_both_modes() {
    let declarations = CLASSES
        .iter()
        .map(|class| format!("--text-code-{class}: #54c5d9;"))
        .collect::<String>();
    let css = format!(":root {{ {declarations} }}");
    for light in [false, true] {
        let palette = styles::palette_from_vars(styles::parse_css_variables_for_mode(&css, light));
        assert_eq!(palette.tokens.len(), CLASSES.len());
        for (name, rgba) in &palette.tokens {
            assert!(
                name.strip_prefix("text-code-")
                    .is_some_and(|class| CLASSES.contains(&class))
            );
            assert_eq!(*rgba, 0x54c5d9ff);
        }
        assert!(palette.bg_rgb.is_none() && palette.text_rgb.is_none() && palette.accent_rgb.is_none());
        assert!(palette.header_rgb.is_none() && palette.muted_rgb.is_none());
    }
}

#[test]
fn code_block_base_tokens_are_separate_from_body_colors() {
    let css = ":root { --text-code: #112233; --background-code: #ddeeff; --text-code-property: #050403; }";
    for light in [false, true] {
        let palette = styles::palette_from_vars(styles::parse_css_variables_for_mode(css, light));
        assert!(palette.tokens.contains(&("text-code".to_owned(), 0x112233ff)));
        assert!(palette.tokens.contains(&("background-code".to_owned(), 0xddeeffff)));
        assert!(palette.tokens.contains(&("text-code-property".to_owned(), 0x050403ff)));
        assert!(palette.bg_rgb.is_none() && palette.text_rgb.is_none());
    }
}

fn palette_class<'a>(image: &Image, address: usize, names: &'a [String]) -> Option<&'a str> {
    // The classifier selects one of the native palette getters by address.
    // A getter reads a single packed colour from the palette and returns it.
    let bytes = image.read(address, 15)?;
    let mut decoder = Decoder::new(64, bytes, DecoderOptions::NONE);
    let read = decoder.decode();
    if read.code() != Code::Mov_r32_rm32
        || read.op0_register() != Register::EAX
        || read.memory_base() != Register::RCX
        || read.memory_index() != Register::None
        || decoder.decode().mnemonic() != Mnemonic::Ret
    {
        return None;
    }
    let offset = read.memory_displacement64() as usize;
    names.get(offset / size_of::<u32>())?.strip_prefix("text-code-")
}

#[test]
fn native_code_blocks_and_editor_read_the_supported_syntax_palette_classes() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let (_, _, layout) = theme_engine::locate_palette_mix(&image).expect("Phoenix palette layout");
    let names = theme_engine::locate_token_names(&image, layout.color_count()).expect("native palette names");
    // JSON in plugin modals also paints property names and the block itself.
    // These tokens are separate from the native syntax class selector.
    for token in ["text-code", "background-code", "text-code-property", "border-subtle"] {
        assert!(names.iter().any(|name| name == token), "missing {token}");
    }
    let copy = functions_referencing(&image, b"code-copy-{}-{}");
    let editor: BTreeSet<_> = image
        .functions_in_file(b"discord-desktop-chat-editor-view/src/markdown.rs")
        .into_iter()
        .flat_map(|(start, _)| image.callees(start, Callees::DIRECT))
        .collect();
    let mut readers = BTreeSet::new();
    for block in functions_referencing(&image, b"codeblock") {
        let calls = image.callees(block, Callees::DIRECT);
        if !calls.iter().any(|target| copy.contains(target)) {
            continue;
        }
        for resolver in calls.into_iter().filter(|target| editor.contains(target)) {
            for classifier in image.callees(resolver, Callees::DIRECT) {
                let Some(body) = markup_code(&image, classifier) else {
                    continue;
                };
                let classes: BTreeSet<_> = body
                    .iter()
                    .filter(|i| i.mnemonic() == Mnemonic::Lea && i.is_ip_rel_memory_operand())
                    .filter_map(|i| palette_class(&image, i.ip_rel_memory_address() as usize, &names))
                    .collect();
                if !classes.is_empty() {
                    readers.insert((classifier, classes));
                }
            }
        }
    }
    assert_eq!(readers.len(), 1, "expected one shared class resolver");
    assert_eq!(readers.first().unwrap().1, CLASSES.iter().copied().collect());
}
