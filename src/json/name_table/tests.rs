//! What a lookup costs is counted in names compared and places visited, so
//! that the bound holds on every machine.

use super::{FREE, Key, NameTable};

type Table = NameTable<usize>;

const NAMES: usize = Table::MAX_NAMES;

fn ordinary() -> impl Iterator<Item = String> {
    (0..).map(|number| format!("name{number}"))
}

/// Distinct 16-byte names with one hash: the second word undoes what the
/// first one changed.
fn colliding() -> impl Iterator<Item = String> {
    const SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;
    let state = |first: u64| first.wrapping_mul(SEED).rotate_left(5);
    let target = state(u64::from_le_bytes(*b"aaaaaaaa")) ^ u64::from_le_bytes(*b"PPPPPPPP");
    (0_u32..)
        // The digits that change most come first, where they change every
        // byte of the second word.
        .map(|number| format!("{:08x}", number.swap_bytes()))
        .filter_map(move |first| {
            let word = u64::from_le_bytes(first.as_bytes().try_into().ok()?);
            let second = (state(word) ^ target).to_le_bytes();
            let second = std::str::from_utf8(&second).ok()?;
            Some(first + second)
        })
}

fn filled(names: &[String]) -> Table {
    let mut table = Table::default();
    for (number, name) in names.iter().enumerate() {
        table.insert(Key::new(name), number, name.len());
    }
    table
}

/// The names compared while looking for `name`.
fn comparisons(table: &Table, name: &str) -> usize {
    let mut count = 0;
    table.find(Table::hash(name), |known| {
        count += 1;
        known.as_str() == name
    });
    count
}

#[test]
fn colliding_names_cost_a_bounded_number_of_comparisons() {
    let names: Vec<_> = colliding().take(NAMES).collect();
    let hash = Table::hash(&names[0]);
    assert!(names.iter().all(|name| Table::hash(name) == hash));
    let table = filled(&names);
    assert_eq!(table.len, Table::MAX_PROBE);
    for (number, name) in names.iter().enumerate() {
        assert!(comparisons(&table, name) <= Table::MAX_PROBE);
        let known = table.get(name).map(|(_, number)| *number);
        assert_eq!(known, (number < Table::MAX_PROBE).then_some(number));
    }
}

#[test]
fn ordinary_names_are_remembered() {
    let names: Vec<_> = ordinary().take(NAMES).collect();
    for count in [1, 3, 9, 13, 100, 400, 700, NAMES] {
        let table = filled(&names[..count]);
        assert!(table.len >= count - count / 100, "{} of {count}", table.len);
        assert!(table.hashes.len() <= (4 * count).max(Table::MIN_PLACES));
        let known = names[..count].iter().enumerate().filter(|(number, name)| {
            let known = table.get(name);
            assert!(known.is_none_or(|(_, known)| known == number));
            known.is_some()
        });
        assert_eq!(known.count(), table.len);
        assert!(table.get("another").is_none());
    }
}

#[test]
fn a_full_table_starts_again() {
    let mut table = Table::default();
    let mut before = 0;
    for name in ordinary().take(2 * NAMES) {
        table.insert(Key::new(&name), 0, name.len());
        assert!(table.get(&name).is_some() || table.len == before);
        if table.len < before {
            assert_eq!((before, table.len, table.text), (NAMES, 1, name.len()));
            return;
        }
        before = table.len;
    }
    panic!("the table holds more than {NAMES} names");
}

#[test]
fn a_new_value_takes_the_place_of_the_old_one() {
    let mut table = filled(&["name".to_owned()]);
    table.insert(Key::new("name"), 7, 4);
    assert_eq!(table.len, 1);
    assert_eq!(table.get("name").map(|(_, value)| *value), Some(7));
}

#[test]
fn no_name_has_the_hash_of_a_free_place() {
    assert_ne!(Table::hash(""), FREE);
}
