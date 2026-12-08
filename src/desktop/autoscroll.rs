use std::time::Instant;

pub(super) struct Autoscroll {
    origin: (f64, f64),
    pointer: Option<(f64, f64)>,
    last: Instant,
    pub active: bool,
}

impl Autoscroll {
    pub fn new(origin: (f64, f64)) -> Self {
        Self {
            origin,
            pointer: Some(origin),
            last: Instant::now(),
            active: false,
        }
    }

    pub fn point_at(&mut self, point: Option<(f64, f64)>) {
        self.pointer = point;
    }

    pub fn step(&mut self, now: Instant) -> [f64; 2] {
        let elapsed = now
            .saturating_duration_since(self.last)
            .as_secs_f64()
            .min(0.05);
        self.last = now;
        if !self.active {
            return [0.0; 2];
        }
        self.pointer.map_or([0.0; 2], |(x, y)| {
            [x - self.origin.0, y - self.origin.1].map(|distance| speed(distance) * elapsed)
        })
    }

    pub fn origin(&self) -> (f64, f64) {
        self.origin
    }
}

fn speed(distance: f64) -> f64 {
    let distance_outside_dead_zone = (distance.abs() - 12.0).max(0.0);
    let rate = distance_outside_dead_zone * (2.5 + 0.035 * distance_outside_dead_zone);
    rate.min(1600.0).copysign(distance)
}

#[cfg(test)]
mod tests {
    use super::speed;

    #[test]
    fn autoscroll_has_a_dead_zone_and_accelerates_in_both_directions() {
        assert_eq!(speed(12.0), 0.0);
        assert!(speed(52.0) > 2.0 * speed(32.0));
        assert_eq!(speed(-52.0), -speed(52.0));
        assert_eq!(speed(1000.0), 1600.0);
    }
}
