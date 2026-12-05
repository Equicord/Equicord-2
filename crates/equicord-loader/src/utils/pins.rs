// What the locators found on each known Windows build. The locator tests first check the properties
// the loader relies on and assert inline the values every Windows build shares, so a new build can
// fail there before any pin line prints. The rest is compared here. A build missing from BUILDS skips
// these comparisons and fails this_build_has_pins. Run the tests on it with --nocapture and copy the
// pin lines.

use std::fmt::Debug;

use crate::utils::image::Image;

struct Build {
    id: &'static str,
    pins: &'static [(&'static str, &'static str)],
}

const BUILDS: &[Build] = &[Build {
    id: "41f1b87f-21045000-2100ed98",
    pins: &[
        ("access gate function", "689d843"),
        ("avatar session, url, from string, flag, new, source, into any, size", "[8771838, 877eb73, 79b59a6, 9b0da00, d80a037, 88c85e0, 995a860, 17a]"),
        ("avatar url builder", "877eb73"),
        ("build expiry state", "c3e0820"),
        ("button fields, switch disabled offset, control icons", "((312, 315), 251, [223, 20c, 8f, 8e, 281, 235, 6e])"),
        ("clipboard read, text, item drops, text drops", "(9e54fb0, c5d4850, [9ef5790, e11230], [2a120, 1b06e40])"),
        ("confirm body", "Records { cancel_drop: 9b40e }"),
        ("devtools render branch, getter, popout, resolver", "(5d1f0bf, 5d1edd3, [5d4835d], Some(5eb4174))"),
        ("dismiss mouse down offset, element id offset, App::notify, views offsets", "(198, 390, 9e56430, [2c68, 2c70])"),
        ("gate branch skip", "(66fbedc, [74, 6], [90, 90])"),
        ("gateway frame handler", "eedd290"),
        ("gpui div child button, div child text, push, allocate, switch new, switch into div, button new", "[7d875f0, c584360, c57fe80, 1d112d, d9c8992, c2b27, 885677f]"),
        ("gpui div new, location, div flex, flex col, style mut, text block, div child, into any", "[c60be70, 13982100, c634480, c634820, c620750, b837c, c5842d0, c4f1400]"),
        ("gpui svg new, svg path, svg into any, raster construct, raster add", "[c60c070, 99708f0, 9cff250, 975b6a0, 9d13d60]"),
        ("gpui widget offsets", "[40, 240, 258, 2c0, 330, 32c]"),
        ("hover default style, style offset, behaviour offset, scroll offset", "(c627d80, 460, 4df, Some(438))"),
        ("inputs lookup, field new, field value, input new, input child, value offset, field size", "[9e23430, dab42a1, d810a6b, 92d5cd0, d851045, 98, e8]"),
        ("modal scope", "86286e0"),
        ("modal settings offset, entity read, entity lookup, entities offset, workspace offset, update, api, confirm offset, builder, body offset", "[360, 1d095d, 9e23430, 28, 250, 9e54fe0, 85e1581, 8e8, 73a2979, f0]"),
        ("modal views open, close, upgrade, modal new, modal child, modal any, modal size, on close", "[8d8, 930, 9e5bb60, 8f635d0, 8560c6d, 9680c00, 3b0, 240]"),
        ("notification toast path", "[865b925, c603ea0, 9e4e430]"),
        ("notrack gate, tracker", "[d9307c5, d9299e7]"),
        ("ops messages.rs column 79 location", "176d97d0"),
        ("ops typing.rs column 14 location, lea, function", "[176fc2a0, abdc080, abdbc80]"),
        ("outbox post, flag lookup, index, channel offset, nonce offset", "(b1ede10, a8b2bb0, 1, 50, 58)"),
        ("overlay deferred into any, interactivity offset", "(995e870, 8)"),
        ("placeholder setter", "d81050a"),
        ("profile slot, context, flag, wrapper, drop", "[aa8, 868489d, 51, 86aba98, 2ee20]"),
        ("referenced modal::Modal type names", "[1718c318, 171ca698]"),
        ("referenced text_input::TextInput type names", "[1718b3e0, 171c98e0]"),
        ("rest execute, request, insert, to owned, response drop, header iter, header next, header name", "[b620324, b640e71, b628376, 9d49, b458539, b9952a2, b995cdb, 1169bd85]"),
        ("rest options default store end", "b5280f7"),
        ("rest options default store start", "b52801d"),
        ("rest options shape", "Shape { size: 290, parts_content_type: Some(1c8), content_type: Some(190), flags: Some(280) }"),
        ("rest spawn, join drop, send bytes, box drop, error drop, body, static bytes", "[a56cfb0, b9cb666, b620262, 2e9d0, b45764a, b61fe01, 188759c8]"),
        ("send poll, create message, channel offset", "(a7e2b30, af3ddf0, 2a0)"),
        ("settings render, nav, label, label ctor, normalize, parent, table, icon table, asset loader", "[190091, 18d4c9, 86791f3, 9890690, 86791cb, 8679a15, 13981dc0, 139a0298, 7e36792]"),
        ("settings table starts, table ends, bounds, icon sites", "[[18f7b0, 1c721a, 1c72e6], [18f7bf], [18f7df, 1c7209], [1c781f]]"),
        ("switch label, switch description, button scale, button wide offsets", "[98, b0, 325, 31b]"),
        ("tooltip offsets", "(260, 329)"),
        ("typing entry", "abdbc80"),
        ("users store read, lookup, release, users offset, current offset", "(aadfff0, bb605c0, 3350, 3420, 89d0)"),
        ("users store without a users map", "877e044"),
    ],
}];

fn id(image: &Image) -> Option<String> {
    image.build()?.split_once('-').map(|(_, id)| id.to_owned())
}

const INPUTS: &[&str] = &[
    "rest options default store end",
    "rest options default store start",
    "users store without a users map",
];

enum Pin {
    UnknownBuild,
    Value(&'static str),
}

fn lookup(builds: &[Build], id: &str, name: &str) -> Pin {
    let Some(build) = builds.iter().find(|build| build.id == id) else {
        return Pin::UnknownBuild;
    };
    match build.pins.iter().find(|(pinned, _)| *pinned == name) {
        Some(&(_, value)) => Pin::Value(value),
        None => panic!("{name} is not pinned for build {id}"),
    }
}

pub fn address(image: &Image, name: &str) -> Option<usize> {
    assert!(INPUTS.contains(&name), "{name} is not in INPUTS");
    let id = id(image).unwrap_or_else(|| panic!("{name}: an image without a build id has no input pins"));
    match lookup(BUILDS, &id, name) {
        Pin::UnknownBuild => {
            println!("pin ({name:?}, \"?\"), (an input, find it by hand)");
            None
        }
        Pin::Value(value) => Some(
            usize::from_str_radix(value, 16).unwrap_or_else(|_| panic!("{name} is pinned to {value}, not an address")),
        ),
    }
}

pub fn check<T: Debug + PartialEq>(image: &Image, name: &str, found: T, pinned_in_test: Option<T>) {
    if let Some(expected) = pinned_in_test {
        assert_eq!(found, expected, "{name}");
        return;
    }
    let found = format!("{found:x?}");
    println!("pin ({name:?}, {found:?}),");
    let Some(id) = id(image) else {
        panic!("{name}: an image without a build id needs an inline pin");
    };
    match lookup(BUILDS, &id, name) {
        Pin::UnknownBuild => {}
        Pin::Value(value) => assert_eq!(found, value, "{name} on build {id}"),
    }
}

#[cfg(test)]
mod tests {
    use super::{id, lookup, Build, Pin, BUILDS, INPUTS};
    use crate::utils::image::testing::load;

    #[test]
    fn every_build_pins_every_input() {
        for build in BUILDS {
            for name in INPUTS {
                assert!(
                    matches!(lookup(BUILDS, build.id, name), Pin::Value(_)),
                    "{name} on {}",
                    build.id
                );
            }
        }
    }

    #[test]
    #[should_panic(expected = "rest options default store stat is not pinned for build 1-2-3")]
    fn a_misspelled_name_on_a_known_build_fails() {
        let builds = [Build {
            id: "1-2-3",
            pins: &[("rest options default store start", "1")],
        }];
        assert!(matches!(
            lookup(&builds, "1-2-3", "rest options default store start"),
            Pin::Value("1")
        ));
        lookup(&builds, "1-2-3", "rest options default store stat");
    }

    #[test]
    fn an_unknown_build_has_no_pins() {
        assert!(matches!(
            lookup(BUILDS, "0-0-0", "rest options default store start"),
            Pin::UnknownBuild
        ));
    }

    #[test]
    fn this_build_has_pins() {
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let id = id(&image).expect("EQUICORD_TEST_PE has no build id");
        assert!(
            BUILDS.iter().any(|build| build.id == id),
            "no pins for build {id}: run the locator tests on it with --nocapture --test-threads=1 and add its pin lines"
        );
    }

    #[test]
    fn pins_and_builds_are_named_once() {
        for (i, build) in BUILDS.iter().enumerate() {
            assert!(BUILDS[..i].iter().all(|other| other.id != build.id), "{}", build.id);
            for (j, (name, _)) in build.pins.iter().enumerate() {
                assert!(
                    build.pins[..j].iter().all(|(other, _)| other != name),
                    "{name} on {}",
                    build.id
                );
            }
        }
    }
}
