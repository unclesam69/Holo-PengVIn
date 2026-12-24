//! The merchant's trade: goods, trading posts, prices, orders and the wagon's load. Only rules here
//! (no game calls), so that they can be tested; `merchant.rs` puts them on screen.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt::Write;

pub struct Good {
    pub name: &'static str,
    /// Kilograms and base price of one lot.
    pub weight: u32,
    pub base: f32,
    /// How much of its worth it loses in a market day on the road.
    pub spoils: f32,
    /// What it is worth in each kind of place, against the base (see [`KINDS`]).
    pub at: [f32; 5],
}

pub const KINDS: [&str; 5] = ["Farmstead", "Harbour", "Town", "Workshops", "Roadside inn"];

const fn good(name: &'static str, weight: u32, base: f32, spoils: f32, at: [f32; 5]) -> Good {
    Good { name, weight, base, spoils, at }
}

pub const GOODS: [Good; 12] = [
    good("Grain sacks", 40, 22.0, 0.0, [0.65, 1.10, 1.25, 1.05, 1.20]),
    good("Orchard fruit", 25, 26.0, 0.10, [0.60, 1.20, 1.40, 1.10, 1.25]),
    good("Salt", 30, 34.0, 0.0, [1.35, 0.65, 1.10, 1.15, 1.20]),
    good("Smoked fish", 20, 38.0, 0.05, [1.30, 0.60, 1.25, 1.15, 1.30]),
    good("Wool bales", 30, 46.0, 0.0, [0.65, 1.15, 1.20, 1.35, 1.05]),
    good("Cloth", 20, 78.0, 0.0, [1.25, 1.10, 1.20, 0.65, 1.10]),
    good("Tools", 35, 96.0, 0.0, [1.35, 1.20, 1.05, 0.65, 1.15]),
    good("Lamp oil", 25, 64.0, 0.0, [1.25, 0.70, 1.10, 1.20, 1.30]),
    good("Beeswax", 10, 58.0, 0.0, [0.65, 1.10, 1.35, 1.25, 1.10]),
    good("Cider casks", 45, 72.0, 0.0, [0.70, 1.20, 1.20, 1.15, 1.45]),
    good("Glassware", 15, 130.0, 0.0, [1.20, 1.10, 1.30, 0.65, 1.15]),
    good("Spices", 5, 190.0, 0.0, [1.25, 0.65, 1.35, 1.20, 1.25]),
];

/// The capacity of the wagon as it comes and with each improvement, and what those cost.
pub const WAGONS: [(u32, i64); 4] = [(400, 0), (550, 900), (700, 2600), (900, 6500)];
/// Ranks by the profit made so far.
pub const RANKS: [(i64, &str); 6] =
    [(0, "Pedlar"), (500, "Carter"), (2_000, "Trader"), (6_000, "Merchant"), (18_000, "Master merchant"), (50_000, "Guild elder")];
pub const MAX_POSTS: usize = 8;
/// Two posts closer together than this would be one market.
pub const POST_GAP: f32 = 350.0;
/// Seconds of play in a market day.
pub const DAY: f32 = 300.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Post {
    pub kind: usize,
    pub at: [f32; 3],
    /// How far each price has wandered, and how far the player's own trade has pushed it.
    pub drift: Vec<f32>,
    pub glut: Vec<f32>,
}

/// So many lots of a good wanted at a post, by a day, for a bonus.
#[derive(Clone, Debug, PartialEq)]
pub struct Order {
    pub good: usize,
    pub lots: u32,
    pub to: usize,
    pub by: u32,
    pub pays: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Trade {
    pub purse: i64,
    pub profit: i64,
    pub day: u32,
    pub clock: f32,
    pub wagon: usize,
    /// Lots of each good, what they cost altogether, and how fresh they are.
    pub lots: Vec<u32>,
    pub paid: Vec<f32>,
    pub fresh: Vec<f32>,
    pub posts: Vec<Post>,
    pub orders: Vec<Order>,
    seed: u32,
}

impl Trade {
    pub fn new(seed: u32) -> Self {
        let n = GOODS.len();
        Trade {
            purse: 300,
            profit: 0,
            day: 1,
            clock: 0.0,
            wagon: 0,
            lots: vec![0; n],
            paid: vec![0.0; n],
            fresh: vec![1.0; n],
            posts: Vec::new(),
            orders: Vec::new(),
            seed: seed | 1,
        }
    }

    /// 0 to 1.
    fn roll(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        (self.seed >> 8) as f32 / (1u32 << 24) as f32
    }

    pub fn capacity(&self) -> u32 {
        WAGONS[self.wagon].0
    }

    pub fn weight(&self) -> u32 {
        self.lots.iter().zip(&GOODS).map(|(n, g)| n * g.weight).sum()
    }

    /// How heavy the wagon is for the horse, 0 (empty) to 1 (the biggest wagon, full).
    pub fn load(&self) -> f32 {
        self.weight() as f32 / WAGONS[WAGONS.len() - 1].0 as f32
    }

    pub fn rank(&self) -> &'static str {
        RANKS.iter().rev().find(|r| self.profit >= r.0).map_or(RANKS[0].1, |r| r.1)
    }

    pub fn name(&self, post: usize) -> String {
        let kind = self.posts[post].kind;
        let nth = self.posts[..post].iter().filter(|p| p.kind == kind).count() + 1;
        if nth == 1 { String::from(KINDS[kind]) } else { format!("{} {nth}", KINDS[kind]) }
    }

    fn gap(a: [f32; 3], b: [f32; 3]) -> f32 {
        let (x, y) = (a[0] - b[0], a[1] - b[1]);
        viper_sqrt(x * x + y * y)
    }

    /// The post within `reach` metres.
    pub fn near(&self, at: [f32; 3], reach: f32) -> Option<usize> {
        (0..self.posts.len()).find(|&i| Self::gap(self.posts[i].at, at) < reach)
    }

    pub fn found(&mut self, kind: usize, at: [f32; 3]) -> Result<usize, &'static str> {
        if self.posts.len() >= MAX_POSTS {
            return Err("You already keep as many posts as you can");
        }
        if kind >= KINDS.len() || self.near(at, POST_GAP).is_some() {
            return Err("Too close to another trading post");
        }
        let drift = GOODS.iter().map(|_| 0.92 + 0.16 * self.roll()).collect();
        self.posts.push(Post { kind, at, drift, glut: vec![1.0; GOODS.len()] });
        self.write_orders();
        Ok(self.posts.len() - 1)
    }

    /// Closing a post gives up the orders for it.
    pub fn close(&mut self, post: usize) {
        self.posts.remove(post);
        self.orders.retain(|o| o.to != post);
        for o in &mut self.orders {
            o.to -= (o.to > post) as usize;
        }
    }

    /// What goods from elsewhere are worth more for having come far: up to a third.
    fn far(&self, post: usize) -> f32 {
        let here = self.posts[post].at;
        let most = self.posts.iter().map(|p| Self::gap(p.at, here)).fold(0.0, f32::max);
        1.0 + 0.33 * (most / 6000.0).min(1.0)
    }

    fn worth(&self, post: usize, good: usize) -> f32 {
        let (p, g) = (&self.posts[post], &GOODS[good]);
        let local = g.at[p.kind];
        g.base * if local > 1.0 { local * self.far(post) } else { local } * p.drift[good] * p.glut[good]
    }

    pub fn buy_price(&self, post: usize, good: usize) -> i64 {
        (self.worth(post, good) * 1.06 + 0.5) as i64
    }

    pub fn sell_price(&self, post: usize, good: usize) -> i64 {
        (self.worth(post, good) * 0.94 * self.fresh[good] + 0.5) as i64
    }

    /// What one lot aboard cost.
    pub fn cost(&self, good: usize) -> i64 {
        if self.lots[good] == 0 { 0 } else { (self.paid[good] / self.lots[good] as f32 + 0.5) as i64 }
    }

    pub fn buy(&mut self, post: usize, good: usize) -> Result<i64, &'static str> {
        let price = self.buy_price(post, good);
        if self.weight() + GOODS[good].weight > self.capacity() {
            return Err("The wagon can't carry any more");
        }
        if price > self.purse {
            return Err("Not enough coin");
        }
        self.purse -= price;
        let n = self.lots[good] as f32;
        self.fresh[good] = (self.fresh[good] * n + 1.0) / (n + 1.0);
        self.lots[good] += 1;
        self.paid[good] += price as f32;
        let glut = &mut self.posts[post].glut[good];
        *glut = (*glut * 1.03).min(1.6);
        Ok(price)
    }

    /// Takes a lot off the wagon. Returns what it had cost.
    fn unload(&mut self, good: usize) -> i64 {
        let cost = self.paid[good] / self.lots[good] as f32;
        self.lots[good] -= 1;
        self.paid[good] = if self.lots[good] == 0 { 0.0 } else { self.paid[good] - cost };
        if self.lots[good] == 0 {
            self.fresh[good] = 1.0;
        }
        (cost + 0.5) as i64
    }

    pub fn sell(&mut self, post: usize, good: usize) -> Result<i64, &'static str> {
        if self.lots[good] == 0 {
            return Err("None aboard");
        }
        let price = self.sell_price(post, good);
        let cost = self.unload(good);
        self.purse += price;
        self.profit += price - cost;
        let glut = &mut self.posts[post].glut[good];
        *glut = (*glut * 0.965).max(0.5);
        Ok(price)
    }

    pub fn deliver(&mut self, order: usize, post: usize) -> Result<i64, &'static str> {
        let o = self.orders.get(order).cloned().ok_or("No such order")?;
        if o.to != post {
            return Err("That order is for another post");
        }
        if self.lots[o.good] < o.lots {
            return Err("Not enough aboard yet");
        }
        let cost: i64 = (0..o.lots).map(|_| self.unload(o.good)).sum();
        self.purse += o.pays;
        self.profit += o.pays - cost;
        self.orders.remove(order);
        Ok(o.pays)
    }

    pub fn improve(&mut self) -> Result<u32, &'static str> {
        let &(room, cost) = WAGONS.get(self.wagon + 1).ok_or("The wagon is as big as it gets")?;
        if cost > self.purse {
            return Err("Not enough coin");
        }
        self.purse -= cost;
        self.wagon += 1;
        Ok(room)
    }

    /// Lets time pass. True when a new market day began.
    pub fn pass(&mut self, dt: f32) -> bool {
        self.clock += dt;
        if self.clock < DAY {
            return false;
        }
        self.clock = 0.0;
        self.new_day();
        true
    }

    pub fn new_day(&mut self) {
        self.day += 1;
        for p in 0..self.posts.len() {
            for g in 0..GOODS.len() {
                let step = (self.roll() - 0.5) * 0.18;
                let post = &mut self.posts[p];
                post.drift[g] = (post.drift[g] + (1.0 - post.drift[g]) * 0.15 + step).clamp(0.7, 1.4);
                post.glut[g] += (1.0 - post.glut[g]) * 0.4;
            }
        }
        for ((f, g), _) in self.fresh.iter_mut().zip(&GOODS).zip(&self.lots).filter(|(_, n)| **n > 0) {
            *f = (*f * (1.0 - g.spoils)).max(0.2);
        }
        let day = self.day;
        self.orders.retain(|o| o.by >= day);
        self.write_orders();
    }

    /// Keeps up to three orders open, each for something its post doesn't make itself.
    fn write_orders(&mut self) {
        while self.posts.len() >= 2 && self.orders.len() < 3 {
            let to = (self.roll() * self.posts.len() as f32) as usize % self.posts.len();
            let first = (self.roll() * GOODS.len() as f32) as usize;
            let kind = self.posts[to].kind;
            let Some(good) = (0..GOODS.len()).map(|k| (first + k) % GOODS.len()).find(|&g| {
                GOODS[g].at[kind] > 1.0 && !self.orders.iter().any(|o| o.to == to && o.good == g)
            }) else {
                return;
            };
            let most = (self.capacity() / 2 / GOODS[good].weight).clamp(2, 8);
            let lots = 2 + (self.roll() * (most - 1) as f32) as u32;
            let pays = (GOODS[good].base * GOODS[good].at[kind] * lots as f32 * (1.25 + 0.3 * self.roll())) as i64;
            let by = self.day + 3 + (self.roll() * 4.0) as u32;
            self.orders.push(Order { good, lots, to, by, pays });
        }
    }

    /// The best thing to carry from this post, for the asking: (good, to, gain on a lot).
    pub fn tip(&self, post: usize) -> Option<(usize, usize, i64)> {
        let mut best = None;
        for to in (0..self.posts.len()).filter(|&t| t != post) {
            for good in 0..GOODS.len() {
                let gain = (self.worth(to, good) * 0.94) as i64 - self.buy_price(post, good);
                if gain > best.map_or(0, |b: (usize, usize, i64)| b.2) {
                    best = Some((good, to, gain));
                }
            }
        }
        best
    }

    pub fn write(&self) -> String {
        let mut s = String::from("merchant 1\n");
        let _ = writeln!(s, "now {} {} {} {} {} {}", self.purse, self.profit, self.day, self.clock, self.wagon, self.seed);
        for g in (0..GOODS.len()).filter(|&g| self.lots[g] > 0) {
            let _ = writeln!(s, "cargo {g} {} {} {}", self.lots[g], self.paid[g], self.fresh[g]);
        }
        for p in &self.posts {
            let _ = write!(s, "post {} {} {} {}", p.kind, p.at[0], p.at[1], p.at[2]);
            for v in p.drift.iter().chain(&p.glut) {
                let _ = write!(s, " {v}");
            }
            s.push('\n');
        }
        for o in &self.orders {
            let _ = writeln!(s, "order {} {} {} {} {}", o.good, o.lots, o.to, o.by, o.pays);
        }
        s.push_str("end\n");
        s
    }

    /// None for anything that isn't whole: better to say so than to carry on from half a save.
    pub fn read(text: &str) -> Option<Trade> {
        let mut lines = text.lines();
        if lines.next()? != "merchant 1" || !text.ends_with("\nend\n") {
            return None;
        }
        let mut t = Trade::new(1);
        let mut begun = false;
        for line in lines {
            let mut w = line.split_whitespace();
            let what = w.next()?;
            let v: Vec<f64> = w.map(|x| x.parse().ok().filter(|v: &f64| v.is_finite())).collect::<Option<_>>()?;
            let n = GOODS.len();
            match (what, v.len()) {
                ("now", 6) => {
                    (t.purse, t.profit, t.day, t.clock) = (v[0] as i64, v[1] as i64, v[2] as u32, v[3] as f32);
                    (t.wagon, t.seed) = ((v[4] as usize).min(WAGONS.len() - 1), v[5] as u32 | 1);
                    begun = true;
                }
                ("cargo", 4) if (v[0] as usize) < n => {
                    let g = v[0] as usize;
                    (t.lots[g], t.paid[g], t.fresh[g]) = (v[1] as u32, v[2] as f32, v[3] as f32);
                }
                ("post", k) if k == 4 + 2 * n && (v[0] as usize) < KINDS.len() && t.posts.len() < MAX_POSTS => {
                    let f = |r: core::ops::Range<usize>| v[r].iter().map(|&x| x as f32).collect::<Vec<_>>();
                    t.posts.push(Post { kind: v[0] as usize, at: [v[1] as f32, v[2] as f32, v[3] as f32], drift: f(4..4 + n), glut: f(4 + n..4 + 2 * n) });
                }
                ("order", 5) if (v[0] as usize) < n => {
                    t.orders.push(Order { good: v[0] as usize, lots: v[1] as u32, to: v[2] as usize, by: v[3] as u32, pays: v[4] as i64 });
                }
                ("end", 0) => break,
                _ => return None,
            }
        }
        let posts = t.posts.len();
        (begun && t.orders.iter().all(|o| o.to < posts)).then_some(t)
    }
}

/// (The mod has no standard library to take a root with.)
fn viper_sqrt(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut r = f32::from_bits((x.to_bits() >> 1) + 0x1fbd_1df5);
    for _ in 0..3 {
        r = 0.5 * (r + x / r);
    }
    r
}

#[cfg(test)]
mod market_tests {
    use super::*;

    fn two() -> Trade {
        let mut t = Trade::new(77);
        t.found(0, [0.0, 0.0, 0.0]).unwrap();
        t.found(2, [3000.0, 0.0, 0.0]).unwrap();
        t
    }

    #[test]
    fn hauling_pays_and_trading_in_place_does_not() {
        let mut t = two();
        for g in 0..GOODS.len() {
            for p in 0..2 {
                assert!(t.sell_price(p, g) < t.buy_price(p, g));
            }
        }
        let before = t.purse;
        for _ in 0..5 {
            t.buy(0, 0).unwrap();
        }
        for _ in 0..5 {
            t.sell(1, 0).unwrap();
        }
        assert!(t.purse > before && t.weight() == 0);
        assert!((t.profit - (t.purse - before)).abs() <= 5);
        // Round and round at one post only loses money, however the glut moves.
        let before = t.purse;
        for _ in 0..30 {
            t.buy(0, 0).unwrap();
            t.sell(0, 0).unwrap();
        }
        assert!(t.purse < before);
    }

    #[test]
    fn buying_a_stack_and_selling_it_back_never_gains() {
        for good in 0..GOODS.len() {
            let mut t = two();
            t.purse = 100_000;
            t.wagon = 3;
            let mut n = 0;
            while t.buy(0, good).is_ok() {
                n += 1;
            }
            for _ in 0..n {
                t.sell(0, good).unwrap();
            }
            assert!(t.purse <= 100_000, "{} made {}", GOODS[good].name, t.purse - 100_000);
        }
    }

    #[test]
    fn the_wagon_and_the_purse_have_limits() {
        let mut t = two();
        t.purse = 100_000;
        while t.buy(0, 0).is_ok() {}
        assert!(t.weight() <= t.capacity() && t.weight() + 40 > t.capacity());
        assert!(t.load() > 0.4 && t.load() <= 1.0);
        t.purse = 0;
        assert!(t.improve().is_err() && t.buy(0, 11).is_err());
        assert!(t.found(1, [100.0, 0.0, 0.0]).is_err());
    }

    #[test]
    fn days_keep_prices_sane_and_spoil_fruit() {
        let mut t = two();
        t.buy(0, 1).unwrap();
        for _ in 0..400 {
            t.new_day();
            assert!(t.orders.len() == 3 && t.orders.iter().all(|o| o.by >= t.day && o.to < 2));
        }
        assert!(t.fresh[1] < 0.3);
        for p in &t.posts {
            assert!(p.drift.iter().chain(&p.glut).all(|v| (0.5..=1.6).contains(v)));
        }
        assert!(t.tip(0).is_some());
    }

    #[test]
    fn orders_pay_and_closing_a_post_keeps_the_rest_right() {
        let mut t = two();
        t.found(1, [0.0, 5000.0, 0.0]).unwrap();
        t.orders = vec![
            Order { good: 0, lots: 2, to: 2, by: 9, pays: 90 },
            Order { good: 1, lots: 2, to: 0, by: 9, pays: 90 },
        ];
        t.close(0);
        assert_eq!(t.orders.len(), 1);
        assert_eq!(t.orders[0].to, 1);
        assert!(t.deliver(0, 1).is_err());
        t.lots[0] = 2;
        t.paid[0] = 40.0;
        assert_eq!(t.deliver(0, 1), Ok(90));
        assert_eq!((t.profit, t.lots[0]), (50, 0));
    }

    #[test]
    fn a_save_comes_back_whole_or_not_at_all() {
        let mut t = two();
        t.buy(0, 1).unwrap();
        t.new_day();
        let s = t.write();
        assert_eq!(Trade::read(&s).unwrap(), t);
        for cut in 0..s.len() {
            assert!(Trade::read(&s[..cut]).is_none());
        }
        assert!(Trade::read("").is_none());
        assert!((viper_sqrt(9_000_000.0) - 3000.0).abs() < 0.1);
    }
}
