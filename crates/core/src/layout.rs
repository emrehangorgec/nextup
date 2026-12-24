//! Placing events that overlap side by side.

/// Where an event goes within its day: column `index` of `count`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Column {
    pub index: usize,
    pub count: usize,
}

/// `spans` are start and end in any unit. Events that overlap, directly or through
/// others, share a group and split the width evenly. The result is in input order.
pub fn columns(spans: &[(i64, i64)]) -> Vec<Column> {
    let mut order: Vec<usize> = (0..spans.len()).collect();
    // Longer events first, so they take the left column.
    order.sort_by_key(|&i| (spans[i].0, std::cmp::Reverse(spans[i].1)));

    let mut result = vec![Column { index: 0, count: 1 }; spans.len()];
    let mut group: Vec<usize> = Vec::new();
    let mut ends: Vec<i64> = Vec::new();
    let mut group_end = i64::MIN;

    let close = |group: &mut Vec<usize>, ends: &mut Vec<i64>, result: &mut Vec<Column>| {
        for &i in group.iter() {
            result[i].count = ends.len();
        }
        group.clear();
        ends.clear();
    };

    for i in order {
        let (start, end) = spans[i];
        // Zero-length events still need a place of their own.
        let end = end.max(start + 1);
        if start >= group_end {
            close(&mut group, &mut ends, &mut result);
        }
        let index = ends.iter().position(|&taken| taken <= start).unwrap_or(ends.len());
        if index == ends.len() {
            ends.push(end);
        } else {
            ends[index] = end;
        }
        result[i].index = index;
        group.push(i);
        group_end = group_end.max(end);
    }
    close(&mut group, &mut ends, &mut result);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed(spans: &[(i64, i64)]) -> Vec<(usize, usize)> {
        columns(spans).into_iter().map(|c| (c.index, c.count)).collect()
    }

    #[test]
    fn separate_events_get_the_full_width() {
        assert_eq!(placed(&[(9, 10), (10, 11), (14, 15)]), [(0, 1), (0, 1), (0, 1)]);
    }

    #[test]
    fn overlapping_events_share() {
        assert_eq!(placed(&[(9, 11), (10, 12)]), [(0, 2), (1, 2)]);
    }

    #[test]
    fn a_column_is_reused_once_free() {
        assert_eq!(
            placed(&[(9, 12), (9, 10), (10, 11), (13, 14)]),
            [(0, 2), (1, 2), (1, 2), (0, 1)]
        );
    }

    #[test]
    fn events_without_length_do_not_hide_each_other() {
        assert_eq!(placed(&[(9, 9), (9, 9)]), [(0, 2), (1, 2)]);
    }

    #[test]
    fn nothing_is_fine() {
        assert!(columns(&[]).is_empty());
    }
}
