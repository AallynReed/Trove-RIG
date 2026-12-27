use super::{Filter, Picture};

impl Filter {
    fn reach(self) -> f32 {
        match self {
            Self::Cubic => 2.0,
            Self::Linear => 1.0,
            Self::Box => 0.5,
        }
    }

    fn weight(self, away: f32) -> f32 {
        let (x, square) = (away.abs(), away * away);
        let cubed = |scale: f64| f64::from(x) * scale * f64::from(square);
        match self {
            Self::Cubic if x < 1.0 => {
                (cubed(7.0 / 6.0) + f64::from(square * -2.0) + 8.0 / 9.0) as f32
            }
            Self::Cubic if x < 2.0 => {
                let high = cubed(-7.0 / 18.0) + f64::from(square * 2.0);
                (high + f64::from(x) * (-10.0 / 3.0) + 16.0 / 9.0) as f32
            }
            Self::Linear if x < 1.0 => 1.0 - x,
            Self::Box if -0.5 < away && away <= 0.5 => 1.0,
            _ => 0.0,
        }
    }
}

/// Which pixels of a line go into each new one, and how much. Both ends are mirrored.
fn shares(old: usize, new: usize, filter: Filter) -> Vec<Vec<(usize, f32)>> {
    let scale = match old == 1 || new == 1 {
        true => new as f32 / old as f32,
        false => (new - 1) as f32 / (old - 1) as f32,
    };
    let step = 1.0 / scale;
    let (reach, squeeze) = if scale >= 1.0 {
        (filter.reach(), 1.0)
    } else {
        (step * filter.reach(), scale)
    };
    let place = |i: i32| {
        let end = old as i32;
        (match i {
            ..0 => -i % end,
            i if i < end => i,
            _ => end - (i - end + 1) % end - 1,
        }) as usize
    };
    let share = |i: usize| {
        let middle = i as f32 * step;
        let (from, to) = (middle - reach, middle + reach);
        let from = from as i32 + i32::from(from >= 0.0);
        let to = to as i32 - i32::from(to < 0.0);
        let weights = (from..=to).map(|i| {
            (
                place(i),
                filter.weight((middle - i as f32) * squeeze) * squeeze,
            )
        });
        let mut weights: Vec<_> = weights.collect();
        let whole = 1.0 / weights.iter().fold(0.0, |sum, (_, weight)| sum + weight);
        weights.iter_mut().for_each(|(_, weight)| *weight *= whole);
        weights
    };
    (0..new).map(share).collect()
}

impl Picture {
    pub fn scaled(&self, width: usize, height: usize, filter: Filter) -> Self {
        if (self.width, self.height) == (width, height) {
            return self.clone();
        }
        let across = shares(self.width, width, filter);
        let down = shares(self.height, height, filter);
        let mix = |shares: &[(usize, f32)], pixel: &dyn Fn(usize) -> [f32; 4]| {
            shares.iter().fold([0.0; 4], |sum, &(i, weight)| {
                let pixel = pixel(i);
                std::array::from_fn(|i| sum[i] + weight * pixel[i])
            })
        };
        let mut narrow = Vec::with_capacity(width * self.height);
        for line in self.pixels.chunks(self.width) {
            narrow.extend(
                across
                    .iter()
                    .map(|shares| mix(shares, &|x| line[x].map(f32::from))),
            );
        }
        let mut pixels = Vec::with_capacity(width * height);
        for shares in &down {
            for x in 0..width {
                let pixel = mix(shares, &|y| narrow[y * width + x]);
                pixels.push(pixel.map(|value| (value + 0.5) as u8));
            }
        }
        Self {
            width,
            height,
            pixels,
        }
    }
}
