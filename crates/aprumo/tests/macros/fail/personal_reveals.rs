// (e) `agents: confirm` with a `personal` field writing an action that
// `reveals` availability.
use aprumo::{define_link, define_operation, define_type};

define_type! { Slot {
    attrs: { label: Text display, seats: Qty },
    invariants: [seats >= 0],
    actions: { book: seats -= Qty+ reveals availability(max: 1), reservation_ttl: 10m },
    permissions: { reference: booking, book: booking },
}}
define_type! { Visit {
    attrs: { who: Text display },
    interaction: { at: At -> Slot },
    ops: [reserve],
}}
define_link! { At: Visit -> Slot, ref }
define_operation! { reserve on Visit, group: booking, agents: confirm,
    input: { slot: Id, who: Text max 50 personal },
    uses: { slot: input.slot => reference + slot.book + link(At) },
    apply: |_visit, _input, slot| {
        if let Ok(one) = aprumo::money::QtyDelta::new(1) {
            slot.book(one);
        }
        slot.link_at();
    },
}

fn main() {}
