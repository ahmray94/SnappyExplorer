use std::cmp::Ordering;

use crate::model::{FileEntry, SortColumn, SortDirection};

/// Allocation-free natural alphanumeric comparison (case-insensitive).
/// Ensures "file2.txt" sorts before "file10.txt".
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut i = 0usize;
    let mut j = 0usize;

    while i < ab.len() && j < bb.len() {
        let ca = ab[i];
        let cb = bb[j];

        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            // Skip leading zeros while tracking count for tie-breaking.
            let a_start = i;
            while i < ab.len() && ab[i] == b'0' {
                i += 1;
            }
            let a_num_start = i;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            let a_digits = &ab[a_num_start..i];

            let b_start = j;
            while j < bb.len() && bb[j] == b'0' {
                j += 1;
            }
            let b_num_start = j;
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let b_digits = &bb[b_num_start..j];

            match a_digits.len().cmp(&b_digits.len()) {
                Ordering::Equal => match a_digits.cmp(b_digits) {
                    Ordering::Equal => {
                        let a_zeros = a_num_start - a_start;
                        let b_zeros = b_num_start - b_start;
                        if a_zeros != b_zeros {
                            return a_zeros.cmp(&b_zeros);
                        }
                    }
                    ord => return ord,
                },
                ord => return ord,
            }
        } else {
            let la = ca.to_ascii_lowercase();
            let lb = cb.to_ascii_lowercase();
            if la != lb {
                return la.cmp(&lb);
            }
            i += 1;
            j += 1;
        }
    }

    ab.len().cmp(&bb.len())
}

pub fn sort_entries(entries: &mut [FileEntry], col: SortColumn, dir: SortDirection) {
    entries.sort_unstable_by(|a, b| {
        // Always keep folders grouped at the top for clean scanning.
        if a.is_dir != b.is_dir {
            return if a.is_dir {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }

        let primary = match col {
            SortColumn::Name => natural_cmp(&a.name, &b.name),
            SortColumn::Modified => a.modified_ft.cmp(&b.modified_ft),
            SortColumn::Type => a
                .extension
                .cmp(&b.extension)
                .then_with(|| natural_cmp(&a.type_label, &b.type_label)),
            SortColumn::Size => a.size.cmp(&b.size),
        };

        let directed = match dir {
            SortDirection::Ascending => primary,
            SortDirection::Descending => primary.reverse(),
        };

        if directed == Ordering::Equal {
            natural_cmp(&a.name, &b.name)
        } else {
            directed
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_sorting_handles_numbers_and_case() {
        assert_eq!(natural_cmp("file2.txt", "file10.txt"), Ordering::Less);
        assert_eq!(natural_cmp("File10.txt", "file2.txt"), Ordering::Greater);
        assert_eq!(natural_cmp("img_001.png", "img_02.png"), Ordering::Less);
        assert_eq!(natural_cmp("Alpha", "alpha"), Ordering::Equal);
    }
}
