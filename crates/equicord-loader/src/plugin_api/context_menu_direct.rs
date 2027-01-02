//! The fast DM route bypasses the normal user menu source. Phoenix does
//! attach stable IDs to the Close DM and Profile actions on both routes.
//! Recover each identity from its own callback, without reading a current
//! channel or relying on which other popup was last opened.

use super::*;

const CLOSE: &[u8] = b"close-dm";
const PROFILE: &[u8] = b"user-profile";

#[derive(Clone, Copy)]
struct Field {
    tag: u64,
    offset: usize,
}

pub(super) struct Actions {
    table: usize,
    channel: Field,
    user: Field,
}

static ACTIONS: std::sync::OnceLock<Actions> = std::sync::OnceLock::new();

// In the fast route the dispatcher passes the user unchanged and takes
// the DM channel from the first Some(ChannelId) in UserContextMenuOptions.
fn fast_route(image: &Image, user_menu: usize) -> Option<usize> {
    let outer = image.function_start(image.only_caller(user_menu)?)?;
    let close = functions_referencing(image, CLOSE);
    let routes: Vec<_> = image
        .callees(outer, Callees::CALLS)
        .into_iter()
        .filter(|f| close.contains(f))
        .collect();
    let [route] = routes[..] else { return None };
    let (_, end) = image.function_bounds(outer)?;
    flow::walk(image, outer, end, |ins, state| {
        if ins.op != Op::Call(Target::Direct(route)) {
            return ControlFlow::Continue(());
        }
        let channel = Value::Loaded {
            from: Holder::Argument(4),
            offset: 8,
            size: 8,
        };
        ControlFlow::Break(state.argument(1) == Value::Argument(1) && state.argument(2) == channel)
    })?
    .then_some(route)
}

// Each native ID setter consumes the item returned by the preceding row
// constructor. Its fifth argument borrows the tagged value copied into Rc.
// Follow the selected builder argument into a unique word of that value.
fn capture(image: &Image, builder: usize, item: usize, id: &[u8], argument: u8) -> Option<(usize, usize, Field)> {
    let (_, end) = image.function_bounds(builder)?;
    let mut sites = image
        .find(id)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter(|site| (builder..end).contains(site));
    let site = sites.next()?;
    if sites.next().is_some() {
        return None;
    }
    let &(build, constructor) = image.branches(builder, site, Callees::CALLS).last()?;
    let &(assign, setter) = image.branches(site, end, Callees::CALLS).first()?;
    let size = action(image, constructor, item)?.size;
    if !(16..=ENTRY_LIMIT).contains(&size) || !size.is_multiple_of(8) {
        return None;
    }
    let mut capture = None;
    flow::walk(image, builder, end, |ins, state| {
        if ins.at == build {
            let Value::Stack(slot) = state.argument(4) else {
                return ControlFlow::Break(None);
            };
            let Value::Constant(tag) = state.pointee(Value::Stack(slot)) else {
                return ControlFlow::Break(None);
            };
            let mut fields = (8..size)
                .step_by(8)
                .filter(|&offset| state.pointee(Value::Stack(slot + offset as i64)) == Value::Argument(argument));
            let (Some(offset), None) = (fields.next(), fields.next()) else {
                return ControlFlow::Break(None);
            };
            capture = Some((state.argument(0), Field { tag, offset }));
        }
        if ins.at != assign {
            return ControlFlow::Continue(());
        }
        let Some((item, field)) = capture else {
            return ControlFlow::Break(None);
        };
        let Value::Address(address) = state.argument(2) else {
            return ControlFlow::Break(None);
        };
        let checked = matches!(item, Value::Stack(_))
            && state.argument(1) == item
            && state.argument(3) == Value::Constant(id.len() as u64)
            && image.read(address, id.len()) == Some(id);
        ControlFlow::Break(checked.then_some((constructor, setter, field)))
    })?
}

fn locate(image: &Image, item: usize, user_menu: usize) -> Option<Actions> {
    let builder = fast_route(image, user_menu)?;
    let (constructor, setter, channel) = capture(image, builder, item, CLOSE, 2)?;
    let (profile, set_profile, user) = capture(image, builder, item, PROFILE, 1)?;
    if constructor != profile || setter != set_profile || channel.tag == user.tag {
        return None;
    }
    let action = action(image, constructor, item)?;
    let (_, end) = image.function_bounds(constructor)?;
    let &(allocate, _) = image.branches(constructor, end, Callees::CALLS).get(1)?;
    flow::walk(image, constructor, end, |ins, state| {
        if ins.at == allocate {
            return ControlFlow::Break(state.argument(0) == Value::Argument(4));
        }
        ControlFlow::Continue(())
    })?
    .then_some(Actions {
        table: action.table,
        channel,
        user,
    })
}

pub(in super::super) fn install(image: &Image, item: usize, user_menu: usize) -> Option<()> {
    ACTIONS.set(locate(image, item, user_menu)?).ok()
}

pub(super) fn actions() -> Option<&'static Actions> {
    ACTIONS.get()
}

impl Actions {
    pub(super) fn owns(&self, table: usize) -> bool {
        self.table == table
    }

    pub(super) unsafe fn select(&self, row: *const u8, rc: usize) -> Option<Selected> {
        // SAFETY: the caller matched the action vtable of this live MenuEntry.
        let id = unsafe { SharedString::bytes_at(row.add(ITEM_OFFSET + ITEM_ID_OFFSET), PROFILE.len()) }.ok()?;
        let field = match id {
            CLOSE => self.channel,
            PROFILE => self.user,
            _ => return None,
        };
        let capture = (rc + COUNTS) as *const u8;
        // SAFETY: both offsets are verified inside the vtable size and each
        // variant is read only after checking its tag and native action ID.
        let tag = unsafe { capture.cast::<u64>().read() };
        if tag != field.tag {
            return Some(Selected::Conflict);
        }
        let id_value = unsafe { capture.add(field.offset).cast::<u64>().read() };
        Some(if id == CLOSE {
            Selected::Direct(id_value)
        } else {
            Selected::Profile(id_value)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_menu_targets_locate_the_user_and_channel_captures() {
        use crate::utils::pins::{Id, Offset, Pins};

        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        if image.arm64 {
            return;
        }
        let [message, user, channel, group, _] = locate_builders(&image);
        let (_, item, _) = locate_rows_x86(&image, message.1.unwrap()).expect("menu rows");
        let found = locate(&image, item, user.1.unwrap()).expect("direct DM callbacks");
        let conversations = channels(&image, item, channel.1.unwrap(), group.1.unwrap()).expect("channel callbacks");
        let mut pins = Pins::open(&image, "direct_menu");
        pins.address("leave", conversations.leave_group.expect("Leave Group action"));
        pins.address("actions", found.table);
        pins.pin("close_id", Id(found.channel.tag as usize));
        pins.pin("close_offset", Offset(found.channel.offset));
        pins.pin("profile_id", Id(found.user.tag as usize));
        pins.pin("profile_offset", Offset(found.user.offset));
    }

    #[test]
    fn direct_menu_targets_use_the_native_pair_independent_of_locale_or_prior_menu() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        const DM: u64 = 222222222222222222;
        const USER: u64 = 444444444444444444;
        crate::api::state::reset();
        let actions = Actions {
            table: 123,
            channel: Field { tag: 3, offset: 8 },
            user: Field { tag: 2, offset: 16 },
        };
        let select = |id: &str, label: &str, tag, first, second| {
            let mut entry = MenuEntry([0; ENTRY_LIMIT]);
            let data = [1u64, 1, tag, first, second];
            entry.0[..8].copy_from_slice(&2usize.to_ne_bytes());
            entry.0[16..24].copy_from_slice(&(data.as_ptr() as usize).to_ne_bytes());
            entry.0[24..32].copy_from_slice(&actions.table.to_ne_bytes());
            for (offset, text) in [(ITEM_ID_OFFSET, id), (ITEM_LABEL_OFFSET, label)] {
                let at = ITEM_OFFSET + offset;
                entry.0[at] = text.len() as u8;
                entry.0[at + 1..at + 1 + text.len()].copy_from_slice(text.as_bytes());
            }
            // SAFETY: the synthetic entry borrows the aligned capture for this call.
            unsafe { selection(entry.0.as_ptr(), None, None, None, Some(&actions)) }
        };
        *MENU_SOURCE.lock().unwrap() = Some(MenuSource::GroupDm(DM + 1));
        for (close, profile) in [("Close DM", "Profile"), ("Fermer", "Profil")] {
            let channel = select("close-dm", close, 3, DM, 0).unwrap();
            let user = select("user-profile", profile, 2, 0, USER).unwrap();
            let Ok(Some(found)) = resolve([channel, user].into_iter()) else {
                panic!("missing direct menu target");
            };
            assert_eq!(found.target, "user-context");
            assert_eq!(
                (found.ctx.channel_id, found.ctx.user_id, found.ctx.guild_id),
                (DM, USER, 0)
            );
            assert!(matches!(resolve(std::iter::once(user)), Ok(None)));
            assert!(select("other", close, 3, DM, 0).is_none());
            assert!(resolve([channel, Selected::Direct(DM + 1)].into_iter()).is_err());
            assert!(resolve([channel, user, Selected::Profile(USER + 1)].into_iter()).is_err());
            let invalid = select("close-dm", close, 2, DM, 0).unwrap();
            assert!(resolve(std::iter::once(invalid)).is_err());
        }
        let conflict = json!({"user":{"id":"1"},"private_channels":[
            {"type":1,"id":(DM+1).to_string(),"recipient_ids":[USER.to_string()]}
        ]});
        crate::api::state::ingest("READY", &conflict.to_string());
        assert!(resolve([Selected::Direct(DM), Selected::Profile(USER)].into_iter()).is_err());
        *MENU_SOURCE.lock().unwrap() = None;
        crate::api::state::reset();
    }
}
