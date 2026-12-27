//! An order of triangles that lets graphics cards use vertices again that they just moved.
//!
//! This is Tom Forsyth's linear-speed vertex cache optimization: always take the triangle whose vertices were used
//! last or are almost done.

/// How many vertices the cache is taken to have room for.
const CACHE: usize = 32;
/// Below this a triangle has nothing to do with the last ones, so all others are looked at too.
const POOR: f32 = 0.1;

/// The vertices of a triangle that comes next don't get better the later they were used.
const JUST_USED: f32 = 0.75;

struct Scores {
    /// By the place in the cache.
    recent: [f32; CACHE],
}

impl Scores {
    fn new() -> Self {
        let recent = |place: usize| match place {
            0..3 => JUST_USED,
            _ => (1.0 - (place - 3) as f32 / (CACHE - 3) as f32).powf(1.5),
        };
        Self {
            recent: std::array::from_fn(recent),
        }
    }

    /// `left` is how many triangles still need the vertex.
    fn of(&self, place: Option<usize>, left: usize) -> f32 {
        if left == 0 {
            return -1.0;
        }
        let recent = place.map_or(0.0, |place| self.recent[place]);
        recent + 2.0 * (left as f32).powf(-0.5)
    }
}

/// The same triangles in a better order. All of `indices` have to be below `count`.
pub(crate) fn for_cache(indices: &[[usize; 3]], count: usize) -> Vec<[usize; 3]> {
    let scores = Scores::new();
    let mut left = vec![Vec::new(); count];
    for (triangle, corners) in indices.iter().enumerate() {
        corners.iter().for_each(|&v| left[v].push(triangle));
    }
    let mut vertices: Vec<f32> = left.iter().map(|l| scores.of(None, l.len())).collect();
    let sum = |vertices: &[f32], triangle: usize| {
        let corners = indices[triangle].iter();
        corners.fold(0.0, |sum, &v| sum + vertices[v])
    };
    let mut triangles: Vec<Option<f32>> = (0..indices.len())
        .map(|triangle| Some(sum(&vertices, triangle)))
        .collect();
    let mut cache: Vec<usize> = Vec::with_capacity(CACHE + 3);
    let mut best: Option<(usize, f32)> = None;
    let mut order = Vec::with_capacity(indices.len());
    while order.len() < indices.len() {
        if best.is_none_or(|(_, score)| score < POOR) {
            best = None;
            for (triangle, score) in triangles.iter().enumerate() {
                if let Some(score) = *score
                    && best.is_none_or(|(_, most)| score > most)
                {
                    best = Some((triangle, score));
                }
            }
        }
        let Some((next, _)) = best.take() else { break };
        triangles[next] = None;
        order.push(indices[next]);
        for &v in &indices[next] {
            if let Some(place) = left[v].iter().position(|&own| own == next) {
                left[v].swap_remove(place);
            }
            cache.retain(|&own| own != v);
            cache.insert(0, v);
        }
        for (place, &v) in cache.iter().enumerate() {
            let place = (place < CACHE).then_some(place);
            vertices[v] = scores.of(place, left[v].len());
        }
        for &triangle in cache.iter().flat_map(|&v| &left[v]) {
            let score = sum(&vertices, triangle);
            triangles[triangle] = Some(score);
            if best.is_none_or(|(_, most)| score > most) {
                best = Some((triangle, score));
            }
        }
        cache.truncate(CACHE);
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many vertices have to be moved for each triangle, with room for 16 of them.
    fn misses(order: &[[usize; 3]]) -> f32 {
        let (mut cache, mut missed) = (Vec::new(), 0);
        for v in order.as_flattened() {
            if !cache.contains(v) {
                missed += 1;
                cache.insert(0, *v);
                cache.truncate(16);
            }
        }
        missed as f32 / order.len() as f32
    }

    #[test]
    fn keeps_triangles_together() {
        let side = 24;
        let corner = |x: usize, y: usize| y * (side + 1) + x;
        let mut grid = Vec::new();
        for i in 0..side * side {
            // Far apart from each other.
            let i = i * 101 % (side * side);
            let (x, y) = (i % side, i / side);
            grid.push([corner(x, y), corner(x + 1, y), corner(x, y + 1)]);
            grid.push([corner(x + 1, y), corner(x + 1, y + 1), corner(x, y + 1)]);
        }
        let order = for_cache(&grid, (side + 1) * (side + 1));
        assert!(misses(&grid) > 1.9 && misses(&order) < 0.8);
        let sorted = |list: &[[usize; 3]]| {
            let mut list = list.to_vec();
            list.sort_unstable();
            list
        };
        assert_eq!(sorted(&grid), sorted(&order));
        // A triangle without a surface is no problem.
        assert_eq!(for_cache(&[[1, 1, 0], [1, 1, 1]], 2).len(), 2);
    }
}
