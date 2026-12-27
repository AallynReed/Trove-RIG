//! Finds a short way to say data as single bytes and copies of what came before.

const SHORTEST: usize = 2;
/// A copy this long is taken without looking for anything better.
const GOOD: usize = 256;
/// Copies up to here are also tried cut short.
const CUT: usize = 64;
const TRIES: usize = 48;
const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Literal,
    Copy { distance: usize, length: usize },
}

/// What each step costs in bits, given what the steps before it left behind.
pub trait Prices {
    type State: Clone;

    fn literal(&self, data: &[u8], at: usize, state: &Self::State) -> f32;
    fn distance(&self, at: usize, state: &Self::State, distance: usize) -> f32;
    fn length(&self, at: usize, state: &Self::State, length: usize) -> f32;
    fn after(&self, state: &Self::State, step: Step) -> Self::State;
    /// Distances that are cheaper than others.
    fn cheap<'a>(&self, state: &'a Self::State) -> &'a [usize];
    /// The longest copy there is that isn't longer.
    fn usable(&self, length: usize) -> usize;
}

/// Remembers where the same bytes were before.
pub struct Finder {
    pairs: Vec<u32>,
    heads: Vec<u32>,
    before: Vec<u32>,
    /// Nothing before this is used.
    start: usize,
    farthest: usize,
    longest: usize,
}

impl Finder {
    pub fn new(start: usize, len: usize, farthest: usize, longest: usize) -> Self {
        Self {
            pairs: vec![NONE; 1 << 16],
            heads: vec![NONE; 1 << 16],
            before: vec![NONE; len - start],
            start,
            farthest,
            longest,
        }
    }

    pub fn add(&mut self, data: &[u8], at: usize) {
        if let Some(pair) = pair(data, at) {
            self.pairs[pair] = at as u32;
        }
        if let Some(hash) = hash(data, at) {
            self.before[at - self.start] = self.heads[hash];
            self.heads[hash] = at as u32;
        }
    }

    /// Distances and lengths, each longer than the one before.
    fn find(&self, data: &[u8], at: usize, end: usize, found: &mut Vec<(usize, usize)>) {
        found.clear();
        let end = end.min(at + self.longest);
        let mut best = SHORTEST - 1;
        let mut consider = |other: u32| {
            let other = other as usize;
            if at + best >= end {
                return false;
            }
            if data[other + best] == data[at + best] {
                let length = same(data, other, at, end);
                if length > best {
                    best = length;
                    found.push((at - other, length));
                }
            }
            best < GOOD
        };
        let near = |other: u32| other != NONE && at - other as usize <= self.farthest;
        let last = pair(data, at).map_or(NONE, |pair| self.pairs[pair]);
        if near(last) && !consider(last) {
            return;
        }
        let mut next = hash(data, at).map_or(NONE, |hash| self.heads[hash]);
        for _ in 0..TRIES {
            if !near(next) || !consider(next) {
                return;
            }
            next = self.before[next as usize - self.start];
        }
    }
}

fn pair(data: &[u8], at: usize) -> Option<usize> {
    let bytes = data.get(at..at + 2)?;
    Some(usize::from(bytes[0]) | usize::from(bytes[1]) << 8)
}

fn hash(data: &[u8], at: usize) -> Option<usize> {
    let bytes = data.get(at..at + 3)?;
    let word = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0]);
    Some((word.wrapping_mul(0x9e37_79b1) >> 16) as usize)
}

/// How long what starts at `a` and `b` stays the same.
fn same(data: &[u8], a: usize, b: usize, end: usize) -> usize {
    let (a, b) = (&data[a..], &data[b..end]);
    let whole = a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0);
    let start = 8 * whole.take_while(|(a, b)| a == b).count();
    let rest = a[start..].iter().zip(&b[start..]);
    start + rest.take_while(|(a, b)| a == b).count()
}

struct Node<S> {
    cost: f32,
    step: Step,
    state: Option<S>,
}

/// The steps from `at` to `end`.
pub fn parse<P: Prices>(
    prices: &P,
    finder: &mut Finder,
    data: &[u8],
    at: usize,
    end: usize,
    state: P::State,
) -> Vec<Step> {
    let start = at;
    let mut nodes: Vec<Node<P::State>> = Vec::new();
    nodes.resize_with(end - start + 1, || Node {
        cost: f32::INFINITY,
        step: Step::Literal,
        state: None,
    });
    nodes[0].cost = 0.0;
    nodes[0].state = Some(state);
    let mut found = Vec::new();
    let mut skipped = start;
    for at in start..end {
        let node = &nodes[at - start];
        let cost = node.cost;
        if at < skipped || cost.is_infinite() {
            finder.add(data, at);
            continue;
        }
        let state = match (&node.state, node.step) {
            (Some(state), _) => state.clone(),
            (None, step) => {
                let from = at - start - length(step);
                let before = nodes[from].state.as_ref().expect("a step starts somewhere");
                prices.after(before, step)
            }
        };
        nodes[at - start].state = Some(state.clone());
        let mut reach = |step: Step, more: f32| {
            let node = &mut nodes[at - start + length(step)];
            if cost + more < node.cost {
                (node.cost, node.step) = (cost + more, step);
            }
        };
        reach(Step::Literal, prices.literal(data, at, &state));

        finder.find(data, at, end, &mut found);
        let mut longest = found.last().copied().unwrap_or_default();
        let mut copies = |distance: usize, shortest: usize, most: usize| {
            let base = prices.distance(at, &state, distance);
            let all = shortest..=most.min(CUT);
            for length in all.chain((most > CUT).then_some(most)) {
                let length = prices.usable(length);
                let more = base + prices.length(at, &state, length);
                reach(Step::Copy { distance, length }, more);
            }
        };
        for &distance in prices.cheap(&state) {
            if distance <= at - finder.start && distance <= finder.farthest {
                let limit = end.min(at + finder.longest);
                let most = same(data, at - distance, at, limit);
                if most >= SHORTEST {
                    copies(distance, SHORTEST, most);
                }
                if most >= longest.1 {
                    longest = (distance, most);
                }
            }
        }
        let mut shortest = SHORTEST;
        for &(distance, most) in &found {
            copies(distance, shortest, most);
            shortest = most + 1;
        }
        if longest.1 >= GOOD {
            skipped = at + prices.usable(longest.1);
        }
        finder.add(data, at);
    }

    let mut steps = Vec::new();
    let mut at = end - start;
    while at > 0 {
        let step = nodes[at].step;
        steps.push(step);
        at -= length(step);
    }
    steps.reverse();
    steps
}

pub fn length(step: Step) -> usize {
    match step {
        Step::Literal => 1,
        Step::Copy { length, .. } => length,
    }
}
