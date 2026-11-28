//! Deterministic random generator compatible with `std::mt19937` and the
//! distribution/shuffle behaviour used by the C++ implementation.

use std::fs::File;
use std::io::Read;
use std::time::{SystemTime, UNIX_EPOCH};

pub struct Mt19937 {
    state: [u32; 624],
    index: usize,
}

impl Mt19937 {
    pub fn new(seed: u32) -> Self {
        let mut state = [0u32; 624];
        state[0] = seed;
        for i in 1..624 {
            let previous = state[i - 1];
            state[i] = 1812433253u32
                .wrapping_mul(previous ^ (previous >> 30))
                .wrapping_add(i as u32);
        }
        Self { state, index: 624 }
    }

    /// Seeds from the OS when possible, falling back to the system clock.
    pub fn from_entropy() -> Self {
        let mut bytes = [0u8; 4];
        let seed = File::open("/dev/urandom")
            .and_then(|mut file| file.read_exact(&mut bytes))
            .map(|()| u32::from_le_bytes(bytes))
            .unwrap_or_else(|_| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|time| time.as_nanos() as u32)
                    .unwrap_or(0)
            });
        Self::new(seed)
    }

    pub fn next_u32(&mut self) -> u32 {
        if self.index == 624 {
            for i in 0..624 {
                let value =
                    (self.state[i] & 0x8000_0000) | (self.state[(i + 1) % 624] & 0x7fff_ffff);
                self.state[i] = self.state[(i + 397) % 624]
                    ^ (value >> 1)
                    ^ if value & 1 == 1 { 0x9908_b0df } else { 0 };
            }
            self.index = 0;
        }
        let mut value = self.state[self.index];
        value ^= value >> 11;
        value ^= (value << 7) & 0x9d2c_5680;
        value ^= (value << 15) & 0xefc6_0000;
        value ^= value >> 18;
        self.index += 1;
        value
    }
}

/// Lemire's nearly divisionless downscaling, matching libstdc++'s
/// `uniform_int_distribution` for the small ranges used by this game.
pub fn uniform(rng: &mut Mt19937, range: u32) -> u32 {
    if range <= 1 {
        return 0;
    }
    let threshold = range.wrapping_neg() % range;
    let mut product = (rng.next_u32() as u64) * (range as u64);
    let mut low = product as u32;
    if low < range {
        while low < threshold {
            product = (rng.next_u32() as u64) * (range as u64);
            low = product as u32;
        }
    }
    (product >> 32) as u32
}

/// Fisher-Yates shuffle matching libstdc++'s `std::shuffle` for 28 cards.
pub fn shuffle(items: &mut [usize], rng: &mut Mt19937) {
    let length = items.len();
    if length < 2 {
        return;
    }
    if length % 2 == 0 {
        let first = uniform(rng, 2) as usize;
        items.swap(1, first);
        let mut index = 2;
        while index < length {
            let lower = (index + 1) as u32;
            let upper = lower + 1;
            let combined = uniform(rng, lower * upper) as usize;
            let first_swap = combined / upper as usize;
            let second_swap = combined % upper as usize;
            items.swap(index, first_swap);
            items.swap(index + 1, second_swap);
            index += 2;
        }
    } else {
        for index in 1..length {
            let other = uniform(rng, (index + 1) as u32) as usize;
            items.swap(index, other);
        }
    }
}
