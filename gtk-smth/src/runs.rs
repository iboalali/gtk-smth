//! Several children moving as one run (a tab strip's joined tabs, or the selected tabs
//! dragged together): the orders they move to, and the single moves (`reorder` signals)
//! that get there. Pure functions over any key, so they are tested by value.

/// The single moves that turn `current` into `target`, moving only the keys in `moving`:
/// each is a key and the index it takes once taken out (the `reorder` signal's
/// position), applied one after the other. Keys that don't move must keep their order
/// from `current` in `target`. A moving key goes right after the key before it in
/// `target` (the nearest one present), so keys only one side has are left where they
/// are; moving keys missing from `target` don't move.
pub(crate) fn plan_moves<K: PartialEq + Clone>(current: &[K], target: &[K], moving: &[K]) -> Vec<(K, usize)> {
    let mut list = current.to_vec();
    let mut order: Vec<(usize, &K)> = moving.iter().filter_map(|m| target.iter().position(|t| t == m).map(|t| (t, m))).collect();
    order.sort_by_key(|&(t, _)| t);
    order.dedup_by_key(|(t, _)| *t);
    let mut moves = Vec::new();
    for (t, m) in order {
        let Some(from) = list.iter().position(|k| k == m) else { continue };
        list.remove(from);
        let before = target[..t].iter().rev().find_map(|k| list.iter().position(|l| l == k));
        let to = before.map_or(0, |p| p + 1);
        list.insert(to, m.clone());
        if to != from {
            moves.push((m.clone(), to));
        }
    }
    moves
}

/// `current` with the keys of `run` taken out and put back together, in `run`'s order,
/// where the key `lead` was: the keys before it in `run` right before it, the others
/// right after. How a run gathers beside the dragged child.
pub(crate) fn gathered<K: PartialEq + Clone>(current: &[K], run: &[K], lead: &K) -> Vec<K> {
    let Some(at) = current.iter().position(|k| k == lead) else { return current.to_vec() };
    let others: Vec<K> = current.iter().filter(|k| !run.contains(k)).cloned().collect();
    let before = current[..at].iter().filter(|k| !run.contains(k)).count();
    let mut out = others[..before].to_vec();
    out.extend(run.iter().filter(|k| current.contains(k)).cloned());
    out.extend_from_slice(&others[before..]);
    out
}

/// `current` with the run (the keys of `run`, together in `run`'s order) moved to the
/// place index `to` names, as for a single child: an index after the run's last key puts
/// its last key there, one before its first key puts its first key there; one inside
/// leaves it as it is.
pub(crate) fn run_moved_to<K: PartialEq + Clone>(current: &[K], run: &[K], to: usize) -> Vec<K> {
    let at: Vec<usize> = (0..current.len()).filter(|&n| run.contains(&current[n])).collect();
    let (Some(&first), Some(&last)) = (at.first(), at.last()) else { return current.to_vec() };
    let others: Vec<K> = current.iter().filter(|k| !run.contains(k)).cloned().collect();
    let k = at.len();
    let insert = if to > last {
        (to + 1).saturating_sub(k).min(others.len())
    } else if to < first {
        to.min(others.len())
    } else {
        // In place: just together.
        current[..first].iter().filter(|c| !run.contains(c)).count()
    };
    let mut out = others[..insert].to_vec();
    out.extend(run.iter().filter(|r| current.contains(r)).cloned());
    out.extend_from_slice(&others[insert..]);
    out
}

/// The keys of `current` that kept their order from `previous`, as many as possible,
/// those `keep` says first (a longest common subsequence, weighted): the others are the
/// ones that moved (or are new).
pub(crate) fn unmoved<K: PartialEq>(current: &[K], previous: &[K], keep: &dyn Fn(&K) -> bool) -> Vec<bool> {
    let (n, m) = (current.len(), previous.len());
    let weight = |k: &K| if keep(k) { 3 } else { 2 };
    let mut best = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            best[i][j] = if current[i] == previous[j] { best[i + 1][j + 1] + weight(&current[i]) } else { best[i + 1][j].max(best[i][j + 1]) };
        }
    }
    let mut out = vec![false; n];
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if current[i] == previous[j] && best[i][j] == best[i + 1][j + 1] + weight(&current[i]) {
            out[i] = true;
            i += 1;
            j += 1;
        } else if best[i + 1][j] >= best[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// The order that makes every unit whole again: `current` is each key with its unit
/// (`None`: none), `previous` the order when they last were whole. A unit that came
/// apart because one of its keys moved gathers beside that key, in the unit's order
/// (`previous`'s, new keys after); one that came apart because other keys moved in (or
/// new keys joined inside it) keeps its place and those go right after it.
pub(crate) fn repaired<K: PartialEq + Clone, U: PartialEq + Clone>(current: &[(K, Option<U>)], previous: &[K]) -> Vec<K> {
    let mut order: Vec<K> = current.iter().map(|(k, _)| k.clone()).collect();
    let unit_of = |k: &K| current.iter().find(|(c, _)| c == k).and_then(|(_, u)| u.clone());
    let mut units: Vec<U> = Vec::new();
    for (_, u) in current {
        if let Some(u) = u
            && !units.contains(u)
        {
            units.push(u.clone());
        }
    }
    for unit in units {
        let members: Vec<usize> = (0..order.len()).filter(|&n| unit_of(&order[n]).as_ref() == Some(&unit)).collect();
        let (first, last) = (members[0], members[members.len() - 1]);
        if last - first + 1 == members.len() {
            continue;
        }
        let in_unit = |k: &K| unit_of(k).as_ref() == Some(&unit);
        // The unit's order: as it was, new keys after.
        let mut unit_order: Vec<K> = previous.iter().filter(|k| in_unit(k) && order.contains(k)).cloned().collect();
        unit_order.extend(members.iter().map(|&n| order[n].clone()).filter(|k| !previous.contains(k)));
        let still = unmoved(&order, previous, &in_unit);
        let moved_member = members.iter().copied().find(|&n| !still[n]);
        order = match moved_member {
            Some(n) => gathered(&order, &unit_order, &order[n].clone()),
            None => {
                // Keys inside the unit that aren't in it go right after it.
                let inside: Vec<K> = (first..=last).filter(|&n| !in_unit(&order[n])).map(|n| order[n].clone()).collect();
                let mut out: Vec<K> = order.iter().filter(|k| !inside.contains(k)).cloned().collect();
                let end = out.iter().rposition(in_unit).map_or(out.len(), |p| p + 1);
                for (j, k) in inside.into_iter().enumerate() {
                    out.insert(end + j, k);
                }
                out
            }
        };
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Apply moves the way the container does (`move_index`: out, then in at the index).
    fn apply(mut list: Vec<char>, moves: &[(char, usize)]) -> Vec<char> {
        for &(k, to) in moves {
            let from = list.iter().position(|&c| c == k).unwrap();
            let c = list.remove(from);
            list.insert(to, c);
        }
        list
    }

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn plans_reach_the_target_moving_only_the_run() {
        let cases = [("ABXY", "XYAB", "AB"), ("XYAB", "ABXY", "AB"), ("XAYBZ", "XYABZ", "AB"), ("AXBYC", "XYABC", "ABC"), ("AB", "AB", "AB")];
        for (current, target, moving) in cases {
            let moves = plan_moves(&chars(current), &chars(target), &chars(moving));
            assert!(moves.iter().all(|(k, _)| moving.contains(*k)), "{current} → {target}: only {moving} move");
            assert_eq!(apply(chars(current), &moves), chars(target), "{current} → {target}");
        }
        assert!(plan_moves(&chars("ABC"), &chars("ABC"), &chars("B")).is_empty(), "nothing to do");
    }

    #[test]
    fn a_run_gathers_beside_the_lead_in_order() {
        // Selected A, C, E dragged by C: A comes right before it, E right after.
        assert_eq!(gathered(&chars("ABCDE"), &chars("ACE"), &'C'), chars("BACED"));
        // By A: the others follow it.
        assert_eq!(gathered(&chars("ABCDE"), &chars("ACE"), &'A'), chars("ACEBD"));
        // Together already: nothing changes.
        assert_eq!(gathered(&chars("XABY"), &chars("AB"), &'B'), chars("XABY"));
    }

    #[test]
    fn a_run_moves_as_a_block() {
        // Run BC (indices 1, 2) over D (3): its last takes D's place.
        assert_eq!(run_moved_to(&chars("ABCDE"), &chars("BC"), 3), chars("ADBCE"));
        assert_eq!(run_moved_to(&chars("ABCDE"), &chars("BC"), 4), chars("ADEBC"));
        // Back over A: its first takes A's place.
        assert_eq!(run_moved_to(&chars("ABCDE"), &chars("BC"), 0), chars("BCADE"));
        // Inside: stays.
        assert_eq!(run_moved_to(&chars("ABCDE"), &chars("BC"), 2), chars("ABCDE"));
    }

    fn unit(s: &str, units: &str) -> Vec<(char, Option<char>)> {
        s.chars().zip(units.chars()).map(|(k, u)| (k, (u != '.').then_some(u))).collect()
    }

    #[test]
    fn a_unit_that_lost_a_member_gathers_beside_it() {
        // A and B joined (unit 1); A was moved to the end alone: B follows it.
        assert_eq!(repaired(&unit("BXYA", "1..1"), &chars("ABXY")), chars("XYAB"));
        // B moved to the front: A comes right before it, in the unit's order.
        assert_eq!(repaired(&unit("BXAY", "1.1."), &chars("XABY")), chars("ABXY"));
        // A moved one place to the right, past X.
        assert_eq!(repaired(&unit("BXAC", "1.1."), &chars("ABXC")), chars("XABC"));
    }

    #[test]
    fn a_tab_landing_inside_a_unit_goes_after_it() {
        // X moved between A and B.
        assert_eq!(repaired(&unit("AXBY", "1.1."), &chars("XABY")), chars("ABXY"));
        // A new tab N opened inside the unit.
        assert_eq!(repaired(&unit("ANBY", "1.1."), &chars("ABY")), chars("ABNY"));
        // Whole units stay as they are.
        assert_eq!(repaired(&unit("ABXCD", "11.22"), &chars("ABXCD")), chars("ABXCD"));
    }
}
