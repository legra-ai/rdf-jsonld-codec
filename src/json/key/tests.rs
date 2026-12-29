use std::{num::NonZeroU64, sync::Arc};

use rdf_structural_model::DocumentPosition;

use super::Key;
use crate::json::KeyInterner;

fn at(byte: u64, line: u64) -> DocumentPosition {
    DocumentPosition::new(byte, NonZeroU64::new(line).unwrap())
}

/// A place that has no room is left out. One of more than 4 GiB has room.
#[test]
fn a_place_is_never_wrong() {
    let last = (1 << 48) - 1;
    for name in ["@id", "name", "@graphs"] {
        for line in [1, 1 << 32, last] {
            let place = at(u64::MAX, line);
            assert_eq!(Key::from(name).placed(place).place(), Some(place));
        }
        for line in [last + 1, u64::MAX] {
            let near = Key::from(name).placed(at(1, 1));
            let far = near.placed(at(u64::MAX, line));
            assert_eq!((far.as_str(), far.place()), (name, None));
        }
    }
}

#[test]
fn only_the_first_key_counts_what_all_share() {
    let mut names = KeyInterner::default();
    let first = names.placed_key("name", at(5, 1));
    let second = names.placed_key("name", at(5_000_000_000, 7));
    assert_eq!(
        (first.place_bytes(), second.place_bytes()),
        (4 * size_of::<usize>(), 0)
    );
    assert_eq!(first.place(), Some(at(5, 1)));
    assert_eq!(second.place(), Some(at(5_000_000_000, 7)));
    assert_eq!(names.placed_key("@id", at(1, 1)).place_bytes(), 0);
    // Another document counts as if it were the first.
    let mut names = names.recycled();
    assert_eq!(
        names.placed_key("name", at(5, 1)).place_bytes(),
        4 * size_of::<usize>()
    );
    // Such a name is not remembered, so each one has its own.
    let long = "n".repeat(1000);
    for byte in [1, 2] {
        let key = names.placed_key(&long, at(byte, 1));
        assert_eq!(
            (key.as_str(), key.place()),
            (long.as_str(), Some(at(byte, 1)))
        );
        assert_eq!(key.place_bytes(), 4 * size_of::<usize>());
    }
}

/// A document has one key for each member, so its size is most of what the
/// members of small nodes take.
#[test]
#[cfg(target_pointer_width = "64")]
fn a_place_takes_no_room() {
    assert_eq!(size_of::<Key>(), size_of::<Option<&str>>() + 8);
    assert_eq!(size_of::<Option<Key>>(), size_of::<Key>());
}

#[test]
fn a_name_can_lose_its_place() {
    for name in ["@id", "name"] {
        let key = Key::new(name).placed(at(9, 3)).unplaced();
        assert_eq!((key.as_str(), key.place()), (name, None));
    }
}

#[test]
fn a_new_place_takes_the_old_ones() {
    let old = Key::new("name").placed(at(1, 1));
    let new = Key::from("@graph").in_place_of(&old).placed(at(9, 2));
    assert_eq!((new.as_str(), new.place()), ("@graph", Some(at(9, 2))));
    let again = old.clone().placed(at(9, 2));
    assert_eq!(again.place(), Some(at(9, 2)));
    assert!(Arc::ptr_eq(old.thin().unwrap(), again.thin().unwrap()));
}
