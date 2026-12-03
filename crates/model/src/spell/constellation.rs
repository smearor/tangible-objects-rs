//! Finger-constellation checks - the spatial arrangement a
//! multi-finger gesture's stroke starts form on the surface.
//!
//! Shape matching normalizes each stroke independently, so two
//! fingers ten millimeters or half a meter apart score identically.
//! The constellation gates close that gap: the live finger-down
//! points must be physically plausible for hands and must fit the
//! template's start constellation inside the corridor.

use smearor_commons_geometry::Millimeters;
use smearor_commons_geometry::Vec2;

/// Max gap two fingers of one hand can bridge - a fully spread
/// adult hand reaches ~230 mm thumb-to-pinky; the margin covers
/// reach variation and touch-surface jitter.
pub const HAND_SPAN_MM: f64 = 260.0;

/// Fingers a single hand contributes at most.
pub const HAND_FINGERS_MAX: usize = 5;

/// Independent hand groups an operator places at once.
pub const HANDS_MAX: usize = 2;

/// Connected components of `points` under [`HAND_SPAN_MM`]
/// (union-find over pairwise distances) - each component models one
/// hand's cluster.
pub fn hand_clusters(points: &[Vec2<Millimeters>]) -> Vec<Vec<usize>> {
    let mut parent: Vec<usize> = (0..points.len()).collect();
    for i in 0..points.len() {
        for j in (i + 1)..points.len() {
            if points[i].distance(&points[j]).as_f64() <= HAND_SPAN_MM {
                let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                if a != b {
                    parent[b] = a;
                }
            }
        }
    }
    let roots: Vec<usize> = (0..points.len()).map(|i| root(&mut parent, i)).collect();
    let mut clusters: Vec<Vec<usize>> = Vec::new();
    for (i, &r) in roots.iter().enumerate() {
        match clusters.iter_mut().find(|cluster| roots[cluster[0]] == r) {
            Some(cluster) => cluster.push(i),
            None => clusters.push(vec![i]),
        }
    }
    clusters
}

/// Union-find root with path halving.
fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

/// Whether `points` forms a physically possible constellation: at
/// most [`HANDS_MAX`] hand clusters, none larger than
/// [`HAND_FINGERS_MAX`]. Anything else cannot be a hand gesture, so
/// no spell can legitimately match it.
pub fn plausible_hands(points: &[Vec2<Millimeters>]) -> bool {
    let clusters = hand_clusters(points);
    clusters.len() <= HANDS_MAX
        && clusters
            .iter()
            .all(|cluster| cluster.len() <= HAND_FINGERS_MAX)
}

#[cfg(test)]
mod tests {
    use super::hand_clusters;
    use super::plausible_hands;
    use smearor_commons_geometry::Millimeters;
    use smearor_commons_geometry::Vec2;

    fn p(x: f64, y: f64) -> Vec2<Millimeters> {
        Vec2::new(x, y)
    }

    #[test]
    fn one_hand_is_one_cluster() {
        let points = vec![p(0.0, 0.0), p(30.0, 20.0), p(60.0, 0.0)];
        assert_eq!(hand_clusters(&points).len(), 1);
        assert!(plausible_hands(&points));
    }

    #[test]
    fn two_hands_are_two_clusters() {
        let points = vec![p(0.0, 0.0), p(40.0, 0.0), p(500.0, 300.0), p(540.0, 300.0)];
        assert_eq!(hand_clusters(&points).len(), 2);
        assert!(plausible_hands(&points));
    }

    #[test]
    fn three_spread_fingers_are_implausible() {
        // Three points each > HAND_SPAN apart - no two hands can
        // cover that.
        let points = vec![p(0.0, 0.0), p(400.0, 0.0), p(800.0, 0.0)];
        assert_eq!(hand_clusters(&points).len(), 3);
        assert!(!plausible_hands(&points));
    }

    #[test]
    fn six_close_fingers_are_implausible() {
        // One cluster of six - a hand never has six fingers.
        let points: Vec<Vec2<Millimeters>> = (0..6).map(|i| p(i as f64 * 30.0, 0.0)).collect();
        assert!(!plausible_hands(&points));
    }
}
