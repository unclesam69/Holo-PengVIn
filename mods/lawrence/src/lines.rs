//! What they say on the road with the wagon. Lawrence: careful, always counting. All of it is our own.

use holo_kit::companion::Lines;
use wagon_api::News;

pub const LINES: Lines = Lines { about, small_talk: &SMALL_TALK };

/// To a piece of news. `nth`: how much was said so far.
fn about(n: &News, nth: usize) -> String {
    let pick = |a: [&str; 2]| a[nth % 2].to_string();
    match n {
        News::Arrived { due: true, .. } => pick(["We have an order to hand over here. Let's do that first.", "Good, we're in time. I'd hate to break my word over a day."]),
        News::Arrived { place, .. } => {
            if nth % 2 == 0 {
                format!("Here we are, {place}. Prices first, supplies after.")
            } else {
                format!("{place}. Let me hear what people are asking for before we unload.")
            }
        }
        News::Tip { good, to } => {
            if nth % 2 == 0 {
                format!("I'd load {good} here and take them to {to}. The margin looks sound.")
            } else {
                format!("{good}, bought here and sold at {to}. That should pay for the road.")
            }
        }
        News::Dawn => pick(["New day. Yesterday's prices are only a rumour now.", "Another market day. Let's not sit on this load too long."]),
        News::Heavy => pick(["We're heavy. Give the horse room, and brake early.", "A full wagon is a slow wagon. No galloping downhill."]),
        News::Sold { gain } if *gain > 0 => pick(["That's a fair profit. Small ones add up.", "Sold, and nobody feels cheated. That's how you get to come back."]),
        News::Sold { .. } => pick(["A loss. Better now than after it sat another week.", "That one's on me. I misread the market."]),
        News::Delivered => pick(["Delivered as agreed. A good name is worth more than the coin.", "That settles the order. I'll look at who else is asking."]),
        News::Founded => pick(["A new post. One more place that knows our name.", "This spot will do. Traffic, shade, and room to turn the wagon."]),
    }
}

const SMALL_TALK: [&str; 6] = [
    "If the axle holds until the next post, I'll call it a good day.",
    "Funny. Everyone overtakes us, and nobody carries anything.",
    "I keep thinking there's a better price one town further on. There usually is.",
    "The horse is pulling evenly. That's worth more than speed.",
    "Glass, salt, cloth. Every load has its own way of going wrong.",
    "Quiet road. I'll take that over an exciting one.",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_two_things_to_say_to_everything() {
        let place = || String::from("Vice Port");
        for n in [
            News::Arrived { place: place(), due: true },
            News::Arrived { place: place(), due: false },
            News::Tip { good: String::from("Salt"), to: place() },
            News::Dawn,
            News::Heavy,
            News::Sold { gain: 5 },
            News::Sold { gain: -5 },
            News::Delivered,
            News::Founded,
        ] {
            let (a, b) = (about(&n, 0), about(&n, 1));
            assert!(!a.is_empty() && !b.is_empty() && a != b, "{n:?}");
            assert_eq!(a, about(&n, 2));
        }
    }
}
