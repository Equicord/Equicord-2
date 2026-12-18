// Phoenix asks the app access experiments (`2026-11-phoenix-app-access`, `2026-12-phoenix-app-access-desktop`
// and later months) both to let an account in and to send native notifications. Every function that loads
// one of their definitions answers whether access is granted, so each one is made to answer yes.
use crate::utils::image::Image;

const EXPERIMENT: &[u8] = b"-phoenix-app-access";
const DESKTOP: &[u8] = b"-desktop";
const MONTH: usize = b"2026-11".len();
// A definition starts with one slice in front of its name slice.
const NAME_FIELD: usize = 16;

// No file I/O, so it is safe to call from the entry point under the loader lock.
pub fn open(image: &Image) -> String {
    const GRANTED: &[u8] = &[0xB0, 0x01, 0xC3]; // mov al,1; ret
    const GRANTED_ARM64: &[u8] = &[0x20, 0x00, 0x80, 0x52, 0xC0, 0x03, 0x5F, 0xD6]; // mov w0,#1; ret

    let evaluators = match evaluators(image) {
        Ok(evaluators) => evaluators,
        Err(error) => return error,
    };
    let granted = if image.arm64 { GRANTED_ARM64 } else { GRANTED };
    let failed: Vec<usize> = evaluators
        .iter()
        .copied()
        // SAFETY: each evaluator starts a function in this image's code that loads an app access experiment.
        .filter(|&evaluator| !unsafe { image.write(evaluator, granted) })
        .collect();
    if failed.is_empty() {
        format!(
            "access gate: granted ({} evaluators at {evaluators:#x?})",
            evaluators.len()
        )
    } else {
        format!("access gate: could not patch {failed:#x?} of {evaluators:#x?}")
    }
}

fn evaluators(image: &Image) -> Result<Vec<usize>, String> {
    let mut names: Vec<&[u8]> = image
        .find(EXPERIMENT)
        .into_iter()
        .filter_map(|at| image.read(at.checked_sub(MONTH)?, MONTH + EXPERIMENT.len() + DESKTOP.len()))
        .flat_map(|name| [&name[..name.len() - DESKTOP.len()], name])
        .collect();
    names.sort_unstable();
    names.dedup();
    let mut found: Vec<usize> = names
        .into_iter()
        .flat_map(|name| image.literal_slice_refs(name))
        .filter_map(|slot| slot.checked_sub(NAME_FIELD))
        .flat_map(|definition| image.lea_refs(definition))
        .filter_map(|lea| image.function_bounds(lea).map(|(start, _)| start))
        .collect();
    found.sort_unstable();
    found.dedup();
    if found.is_empty() {
        return Err("access gate: no function loads an app access experiment".to_owned());
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    #[test]
    fn locates_every_app_access_evaluator() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let evaluators = super::evaluators(&image).unwrap_or_else(|refusal| panic!("{variable}: {refusal}"));
            Pins::open(&image, "gate").addresses("evaluators", evaluators);
        }
    }
}
