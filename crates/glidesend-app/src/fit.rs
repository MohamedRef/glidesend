//! Which files of an incoming request fit in the room this device has. A request too large for
//! the free space is not simply refused: the user picks what to take, by hand or with one tap
//! on "most files" or "most data".

/// Files of a request chosen to fit, by id in the request's order, and their total size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub ids: Vec<String>,
    pub bytes: u64,
}

/// As many files as fit in `room`: the smallest first.
pub fn most_files(files: &[(String, u64)], room: u64) -> Pick {
    let mut order: Vec<usize> = (0..files.len()).collect();
    order.sort_by_key(|&i| files[i].1);
    take_in_order(files, &order, room)
}

/// As many bytes as fit in `room`. Worked out exactly (on sizes rounded up to a small unit, so
/// the pick always fits) when the request is small enough, else the largest files first.
pub fn most_data(files: &[(String, u64)], room: u64) -> Pick {
    let mut order: Vec<usize> = (0..files.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(files[i].1));
    let greedy = take_in_order(files, &order, room);
    match best_sum(files, room) {
        Some(exact) if exact.bytes > greedy.bytes => exact,
        _ => greedy,
    }
}

/// Takes files in `order` while they fit; the pick lists them in the request's order.
fn take_in_order(files: &[(String, u64)], order: &[usize], room: u64) -> Pick {
    let mut left = room;
    let mut chosen = vec![false; files.len()];
    for &i in order {
        if files[i].1 <= left {
            left -= files[i].1;
            chosen[i] = true;
        }
    }
    pick_of(files, &chosen)
}

fn pick_of(files: &[(String, u64)], chosen: &[bool]) -> Pick {
    let mut pick = Pick { ids: Vec::new(), bytes: 0 };
    for (file, _) in files.iter().zip(chosen).filter(|(_, &c)| c) {
        pick.ids.push(file.0.clone());
        pick.bytes += file.1;
    }
    pick
}

/// The subset with the largest total that fits, by subset sums over `room` cut into at most
/// [`BUCKETS`] units. `None` when that table would be too big to work out at once.
fn best_sum(files: &[(String, u64)], room: u64) -> Option<Pick> {
    const BUCKETS: u64 = 20_000;
    const MAX_CELLS: usize = 2_000_000;
    let unit = (room / BUCKETS).max(4096);
    let cap = (room / unit) as usize;
    if files.len().saturating_mul(cap + 1) > MAX_CELLS {
        return None;
    }
    // Rounded up: a pick of whole units never exceeds the room.
    let weight: Vec<usize> = files.iter().map(|(_, size)| size.div_ceil(unit).min(cap as u64 + 1) as usize).collect();
    let words = cap / 64 + 1;
    let mut reach = vec![false; cap + 1];
    reach[0] = true;
    // took[i] marks the sums first reached with file i.
    let mut took = vec![0u64; files.len() * words];
    for (i, &w) in weight.iter().enumerate() {
        if w == 0 || w > cap {
            continue;
        }
        for c in (w..=cap).rev() {
            if !reach[c] && reach[c - w] {
                reach[c] = true;
                took[i * words + c / 64] |= 1 << (c % 64);
            }
        }
    }
    let mut c = (0..=cap).rev().find(|&c| reach[c])?;
    let mut chosen: Vec<bool> = weight.iter().map(|&w| w == 0).collect();
    for i in (0..files.len()).rev() {
        if took[i * words + c / 64] >> (c % 64) & 1 == 1 {
            chosen[i] = true;
            c -= weight[i];
        }
    }
    Some(pick_of(files, &chosen))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1_000_000_000;

    fn files(sizes: &[u64]) -> Vec<(String, u64)> {
        sizes.iter().enumerate().map(|(i, &s)| (format!("f{i}"), s)).collect()
    }

    fn ids(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    /// 10 GB offered to a device with 5 GB free: "most files" takes the small ones, "most data"
    /// the pair that fills the room best, which largest-first alone would miss.
    #[test]
    fn ten_gigabytes_into_five() {
        let offered = files(&[4 * GB, 3 * GB, 2 * GB, GB / 2, GB / 2]);
        assert_eq!(offered.iter().map(|f| f.1).sum::<u64>(), 10 * GB);
        let room = 5 * GB;

        let many = most_files(&offered, room);
        assert_eq!(many.ids, ids(&["f2", "f3", "f4"]));
        assert_eq!(many.bytes, 3 * GB);

        let big = most_data(&offered, room);
        assert_eq!(big.bytes, 5 * GB, "{big:?}");
        assert!(big.ids == ids(&["f1", "f2"]) || big.ids == ids(&["f0", "f3", "f4"]), "{big:?}");
    }

    /// Largest-first takes 4 and then nothing fits; the exact pick takes 3 + 3.
    #[test]
    fn the_exact_pick_beats_largest_first() {
        let offered = files(&[4 * GB, 3 * GB, 3 * GB]);
        let pick = most_data(&offered, 6 * GB);
        assert_eq!(pick, Pick { ids: ids(&["f1", "f2"]), bytes: 6 * GB });
    }

    #[test]
    fn a_pick_never_goes_over_the_room() {
        // Sizes that do not fall on the rounding unit.
        let offered: Vec<(String, u64)> =
            (0..300u64).map(|i| (format!("p{i}"), 1_234_567 + i * 98_765)).collect();
        for room in [0, 1, 4096, 50_000_000, 123_456_789, 2 * GB] {
            for pick in [most_files(&offered, room), most_data(&offered, room)] {
                assert!(pick.bytes <= room, "room {room}: {}", pick.bytes);
                let sum: u64 =
                    offered.iter().filter(|(id, _)| pick.ids.contains(id)).map(|(_, s)| s).sum();
                assert_eq!(sum, pick.bytes);
            }
        }
    }

    #[test]
    fn nothing_fits_and_empty_files_cost_nothing() {
        let offered = files(&[7 * GB, 0, 6 * GB]);
        assert_eq!(most_data(&offered, 5 * GB), Pick { ids: ids(&["f1"]), bytes: 0 });
        assert_eq!(most_files(&offered, 5 * GB), Pick { ids: ids(&["f1"]), bytes: 0 });
    }

    /// Too many files for the exact table: largest first still gives a pick that fits.
    #[test]
    fn a_huge_request_falls_back_to_largest_first() {
        let offered: Vec<(String, u64)> = (0..5_000u64).map(|i| (format!("x{i}"), 1_000_000 + i)).collect();
        let pick = most_data(&offered, 3 * GB);
        assert!(pick.bytes <= 3 * GB && pick.bytes > 2 * GB, "{}", pick.bytes);
    }
}
