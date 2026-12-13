//! GPUI's `Rc<RefCell<Point<Pixels>>>` scroll offset, read and written in place. The `RcBox` is the strong
//! and weak counts, the `RefCell` borrow flag, then the point's x and y.

const STRONG: usize = 0;
const BORROW: usize = 0x10;
const POINT: usize = 0x18;
const Y: usize = 0x1c;

/// A pointer to an `RcBox<RefCell<Point<Pixels>>>`. Every method reads or writes through it, so each call needs
/// the box to be live (or, for `init`, the allocation to be `[usize; 4]` and writable) on the GPUI thread.
#[derive(Clone, Copy)]
pub(crate) struct ScrollOffset(*mut u8);

impl ScrollOffset {
    pub(crate) fn new(rc: *mut u8) -> ScrollOffset {
        ScrollOffset(rc)
    }

    /// Lays out a fresh box: one strong and one weak count, not borrowed, at the origin.
    pub(crate) unsafe fn init(self) {
        self.0.cast::<[usize; 4]>().write([1, 1, 0, 0]);
    }

    pub(crate) unsafe fn strong(self) -> usize {
        self.0.add(STRONG).cast::<usize>().read()
    }

    pub(crate) unsafe fn retain(self) {
        self.0.add(STRONG).cast::<usize>().write(self.strong() + 1);
    }

    pub(crate) unsafe fn borrow(self) -> isize {
        self.0.add(BORROW).cast::<isize>().read()
    }

    pub(crate) unsafe fn reset(self) {
        self.0.add(POINT).cast::<[f32; 2]>().write([0.0; 2]);
    }

    pub(crate) unsafe fn y(self) -> f32 {
        self.0.add(Y).cast::<f32>().read()
    }

    #[cfg(windows)]
    pub(crate) unsafe fn y_mut<'a>(self) -> &'a mut f32 {
        &mut *self.0.add(Y).cast::<f32>()
    }
}

#[cfg(test)]
mod tests {
    use super::ScrollOffset;

    fn rc_box(strong: usize, weak: usize, borrow: isize, x: f32, y: f32) -> [usize; 4] {
        let point = u64::from(x.to_bits()) | (u64::from(y.to_bits()) << 32);
        [strong, weak, borrow as usize, point as usize]
    }

    #[test]
    fn reads_the_counts_the_borrow_flag_and_y_from_their_own_fields() {
        let mut memory = rc_box(2, 1, -1, 12.5, -40.0);
        let offset = ScrollOffset::new(memory.as_mut_ptr().cast());
        // SAFETY: `memory` is laid out as the RcBox and outlives every read.
        unsafe {
            assert_eq!(offset.strong(), 2);
            assert_eq!(offset.borrow(), -1);
            assert_eq!(offset.y(), -40.0);
        }
    }

    #[test]
    fn retain_adds_one_strong_count_and_leaves_the_rest() {
        let mut memory = rc_box(2, 1, 0, 12.5, -40.0);
        // SAFETY: `memory` is laid out as the RcBox.
        unsafe { ScrollOffset::new(memory.as_mut_ptr().cast()).retain() };
        assert_eq!(memory, rc_box(3, 1, 0, 12.5, -40.0));
    }

    #[test]
    fn reset_zeroes_the_point_and_nothing_else() {
        let mut memory = rc_box(2, 1, 0, 12.5, -40.0);
        // SAFETY: `memory` is laid out as the RcBox.
        unsafe { ScrollOffset::new(memory.as_mut_ptr().cast()).reset() };
        assert_eq!(memory, [2, 1, 0, 0]);
    }

    #[test]
    fn init_lays_out_one_strong_one_weak_unborrowed_at_the_origin() {
        let mut memory = [7usize; 4];
        // SAFETY: `memory` is a writable `[usize; 4]`.
        unsafe { ScrollOffset::new(memory.as_mut_ptr().cast()).init() };
        assert_eq!(memory, [1, 1, 0, 0]);
    }

    #[cfg(windows)]
    #[test]
    fn y_mut_writes_only_y() {
        let mut memory = rc_box(2, 1, 0, 12.5, -40.0);
        // SAFETY: `memory` is laid out as the RcBox and outlives the borrow.
        unsafe { *ScrollOffset::new(memory.as_mut_ptr().cast()).y_mut() = -8.0 };
        assert_eq!(memory, rc_box(2, 1, 0, 12.5, -8.0));
    }
}
