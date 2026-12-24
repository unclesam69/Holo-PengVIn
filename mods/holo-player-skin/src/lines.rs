//! What they say on the road with the wagon. Holo: quick and teasing. All of it is our own.

use holo_kit::companion::Lines;
use wagon_api::News;

pub const LINES: Lines = Lines { about, small_talk: &SMALL_TALK };

/// To a piece of news. `nth`: how much was said so far.
fn about(n: &News, nth: usize) -> String {
    let pick = |a: [&str; 2]| a[nth % 2].to_string();
    match n {
        News::Arrived { due: true, .. } => pick(["They have been waiting for what we carry. Let them wait one breath longer.", "Someone here owes us coin. My favourite kind of someone."]),
        News::Arrived { place, .. } => {
            if nth % 2 == 0 {
                format!("{place} already? I had only just got comfortable.")
            } else {
                format!("{place}. I can smell supper from here.")
            }
        }
        News::Tip { good, to } => {
            if nth % 2 == 0 {
                format!("{good} are cheap here. They sounded hungry for them at {to}, did they not?")
            } else {
                format!("If you do not carry {good} to {to}, someone duller will.")
            }
        }
        News::Dawn => pick(["A new day, and new prices. Do not look so worried.", "Morning. The market has moved, and I have not."]),
        News::Heavy => pick(["The horse is giving you a look. I would listen to the horse.", "Any more on this wagon and I shall be walking. I shall not be walking."]),
        News::Sold { gain } if *gain > 0 => pick(["Did you see that face? You could have asked for more.", "Well sold. I accept my share in food."]),
        News::Sold { .. } => pick(["You sold that for less than you gave. Generous of you.", "We shall call that a lesson, and lessons cost."]),
        News::Delivered => pick(["Paid in full. Say it slowly, I like the sound.", "A promise kept, and a heavier purse."]),
        News::Founded => pick(["So this is ours now? It could use a softer place to sit.", "A post of our own. I shall inspect the food myself."]),
    }
}

const SMALL_TALK: [&str; 6] = [
    "Must every road here be so straight? A bend would be a kindness.",
    "Wake me if something interesting happens. Or if there is food.",
    "Those iron carts make such a noise, and still they all stand in one long line.",
    "You are counting in your head again. Your lips move.",
    "The wind has salt in it. Is it always this warm here?",
    "I would trade you one apple for the reins. No? Then I keep the apple.",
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
