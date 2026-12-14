// Leaked copies of the texts Phoenix keeps as a `&'static str`: element ids, click arguments and asset paths. Phoenix
// keeps the id of an element by pointer and builds an image from a `&'static str`, so these can never be freed. Text
// that is only shown goes to Phoenix as an owned `SharedString` instead. Ids and arguments come from small fixed sets,
// asset paths and image addresses come from what is shown, so each has its own pool and one cannot crowd out the other.

use crate::utils::intern::{Interner, PoolFull};

const MOST_TEXTS: usize = 16_384;
const MOST_TEXT_BYTES: usize = 4 << 20;
const MOST_ASSETS: usize = 4_096;
const MOST_ASSET_BYTES: usize = 4 << 20;

static TEXTS: Pool = Pool::new("gpui ids and arguments", MOST_TEXTS, MOST_TEXT_BYTES);
static ASSETS: Pool = Pool::new("gpui asset paths", MOST_ASSETS, MOST_ASSET_BYTES);

struct Pool {
    interner: Interner,
}

impl Pool {
    const fn new(name: &'static str, most_texts: usize, most_bytes: usize) -> Pool {
        Pool {
            interner: Interner::new(name, most_texts, most_bytes),
        }
    }

    fn get(&self, text: &str) -> Result<&'static str, PoolFull> {
        self.interner.get(text)
    }
}

pub fn interned(text: &str) -> Result<&'static str, PoolFull> {
    TEXTS.get(text)
}

pub fn interned_asset(path: &str) -> Result<&'static str, PoolFull> {
    ASSETS.get(path)
}

pub fn intern(text: String) -> &'static str {
    static TEXTS: std::sync::Mutex<Option<std::collections::HashSet<&'static str>>> = std::sync::Mutex::new(None);
    let mut texts = TEXTS.lock().unwrap_or_else(|error| error.into_inner());
    let texts = texts.get_or_insert_default();
    match texts.get(text.as_str()) {
        Some(text) => text,
        None => {
            let text: &'static str = Box::leak(text.into_boxed_str());
            texts.insert(text);
            text
        }
    }
}
