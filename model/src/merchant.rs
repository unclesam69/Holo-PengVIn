//! Merchant's Road: trading from the wagon. The player founds posts wherever they drive, buys where
//! a thing is made and sells where it is wanted. The rules are in `market.rs`; here they meet the
//! game: the menu, the map, the messages and the save (`merchant.txt` in the mod's folder). The
//! purse is the mod's own: the game's money is never touched.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

use viper::menu::{Event, Menu, MenuHandler, Page, Row};
use viper::{Blip, BlipType, Game, Result, Vec3};

use crate::horse_cart::HorseCart;
use crate::market::{Trade, DAY, GOODS, KINDS, POST_GAP, WAGONS};

const SAVE: &str = "merchant.txt";
/// How near the wagon and the player have to be to trade.
const REACH: f32 = 30.0;

#[derive(Default)]
pub struct Merchant {
    trade: Option<Trade>,
    /// The save is there but can't be read: it is left alone, and nothing is written over it.
    broken: bool,
    blips: Vec<Blip>,
    /// The posts changed: their marks on the map have to be made again.
    redraw: bool,
    /// Which post the wagon stands at.
    here: Option<usize>,
    /// Where the wagon is, while it is out, standing still or not.
    wagon: Option<(Vec3, bool)>,
    last: Option<u64>,
    check_in: f32,
    /// What there is to talk about, for whoever rides along.
    pub news: Vec<News>,
    /// Coin changed hands.
    pub paid: bool,
}

/// Something worth a word.
pub enum News {
    Arrived { place: String, due: bool },
    /// Good value to carry from here: what, and where to.
    Tip { good: &'static str, to: String },
    Dawn,
    Heavy,
    Sold { gain: i64 },
    Delivered,
    Founded,
}

impl Merchant {
    fn load(&mut self, g: &Game<'_>) {
        if self.trade.is_some() || self.broken {
            return;
        }
        self.trade = match g.read_mod_text(SAVE) {
            Ok(text) => Trade::read(&text),
            Err(viper::Error::NotFound) => Some(Trade::new(viper_rt::sys::now_ms() as u32)),
            Err(_) => None,
        };
        self.broken = self.trade.is_none();
        self.redraw = true;
        match &self.trade {
            Some(t) => viper::log!("merchant: day {}, purse {}, {} posts, {} kg aboard", t.day, t.purse, t.posts.len(), t.weight()),
            None => viper::log!("merchant: {SAVE} can't be read; trading is off and the file is left as it is"),
        }
    }

    fn save(&self, g: &Game<'_>) {
        if let Some(Err(e)) = self.trade.as_ref().map(|t| g.write_mod_file(SAVE, t.write().as_bytes())) {
            viper::log!("merchant: not saved: {e:?}");
        }
    }

    fn unmark(&mut self, g: &Game<'_>) {
        for b in self.blips.drain(..) {
            let _ = g.remove_blip(b);
        }
    }

    fn mark(&mut self, g: &Game<'_>) {
        self.unmark(g);
        let Some(t) = &self.trade else { return };
        let Some(kind) = pick_blip(g) else { return };
        for (i, p) in t.posts.iter().enumerate() {
            if let Ok(b) = g.add_blip(kind, Vec3::new(p.at[0], p.at[1], p.at[2])) {
                let _ = g.set_blip_name(b, &format!("Trading post: {}", t.name(i)));
                self.blips.push(b);
            }
        }
        viper::log!("merchant: {} of {} posts on the map", self.blips.len(), t.posts.len());
    }

    pub fn remove(&mut self, g: &Game<'_>) {
        self.unmark(g);
        self.save(g);
    }

    pub fn tick(&mut self, g: &Game<'_>, cart: &mut HorseCart) {
        // (The mod's own frame time is a fixed 1/60.)
        let now = viper_rt::sys::now_ms() as u64;
        let dt = self.last.replace(now).map_or(0.0, |was| now.saturating_sub(was) as f32 / 1000.0).min(0.25);
        self.check_in -= dt;
        if self.check_in > 0.0 {
            return;
        }
        let passed = 0.5 - self.check_in.max(-0.5);
        self.check_in = 0.5;
        let Ok(me) = g.player().and_then(|me| me.position()) else { return };
        self.load(g);
        if core::mem::take(&mut self.redraw) {
            self.mark(g);
        }
        self.wagon = cart.place(g).filter(|(at, _)| (*at - me).length() < REACH).map(|(at, v)| (at, v.abs() < 0.3));
        let Some(t) = self.trade.as_mut() else { return };
        cart.load = t.load();
        cart.cargo = (t.weight() * 8).div_ceil(t.capacity()) as u8;
        // Time passes for the trade while the wagon is out.
        let dawn = cart.is_out() && t.pass(passed);
        let here = self.wagon.and_then(|(at, _)| t.near([at.x, at.y, at.z], REACH));
        if here != self.here {
            self.here = here;
            if let Some(p) = here {
                let due = t.orders.iter().filter(|o| o.to == p && t.lots[o.good] >= o.lots).count();
                let _ = g.big_message(&t.name(p), "Trading post", 3.0);
                self.news.push(News::Arrived { place: t.name(p), due: due > 0 });
                if let Some((good, to, _)) = t.tip(p) {
                    self.news.push(News::Tip { good: GOODS[good].name, to: t.name(to) });
                }
                if due > 0 {
                    let _ = g.help_text(&format!("{due} order(s) here can be delivered. T to trade."), 6000);
                }
            }
        }
        if dawn {
            self.news.push(if t.weight() * 10 > t.capacity() * 8 { News::Heavy } else { News::Dawn });
            let _ = g.help_text(&format!("Market day {}: prices have moved.", t.day), 5000);
            self.save(g);
        }
    }
}

/// A mark the game's own map has for a shop, or failing that the waypoint's.
fn pick_blip(g: &Game<'_>) -> Option<BlipType> {
    let known = g.blip_types();
    ["BLIP_SHOP_STORE", "BLIP_SHOP", "BLIP_STORE", "BLIP_BUSINESS", "BLIP_OBJECTIVE"]
        .iter()
        .map(|n| BlipType(viper_rt::hash::joaat(n)))
        .find(|b| known.contains(b))
        .or_else(|| g.waypoint_blip_type().ok())
}

const P_MAIN: u32 = 900;
const P_BUY: u32 = 901;
const P_SELL: u32 = 902;
const P_ORDERS: u32 = 903;
const P_FOUND: u32 = 904;
const P_POSTS: u32 = 905;
const P_CLOSE: u32 = 906;

pub struct TradeMenu {
    shared: Rc<RefCell<crate::FrontendState>>,
}

impl TradeMenu {
    pub fn new(shared: Rc<RefCell<crate::FrontendState>>) -> Self {
        TradeMenu { shared }
    }

    /// The rows of a page, from the trade as it stands.
    fn rows(m: &Merchant, page: u32) -> Vec<Row> {
        let Some(t) = &m.trade else {
            return alloc::vec![Row::action("Trading is off").description("The save, merchant.txt, can't be read. It was left as it is.")];
        };
        let hold = format!("{} / {} kg", t.weight(), t.capacity());
        match page {
            P_MAIN => {
                let place = match (m.here, m.wagon) {
                    (Some(p), _) => t.name(p),
                    (None, Some(_)) => String::from("On the road"),
                    (None, None) => String::from("No wagon near"),
                };
                let tip = match m.here.and_then(|p| t.tip(p)) {
                    Some((good, to, gain)) => format!("Talk at the post: {} should fetch about {gain} more a lot at {}.", GOODS[good].name, t.name(to)),
                    None => String::from("Buy where a thing is made, sell where it is wanted. The further, the better it pays."),
                };
                let next = WAGONS.get(t.wagon + 1);
                alloc::vec![
                    Row::submenu("Buy goods").detail(place).description(tip),
                    Row::submenu("Sell cargo").detail(hold).description("What is aboard, and what it would fetch here."),
                    Row::submenu("Orders").detail(format!("{} open", t.orders.len())).description("Lots wanted at a post by a day, paid above the market."),
                    Row::submenu("Trading posts").detail(format!("{}", t.posts.len())).description("Your posts. Choose one to set it as your waypoint."),
                    Row::submenu("Found a post here").description("Stop the wagon somewhere new and open a market there."),
                    Row::action("Enlarge the wagon")
                        .detail(next.map_or(String::from("done"), |w| format!("{} coin", w.1)))
                        .description(next.map_or(String::from("It is as big as it gets."), |w| format!("Room for {} kg. A heavier load is slower to pull and to stop.", w.0))),
                    Row::action("Purse").detail(format!("{} coin", t.purse)).description(format!(
                        "{}. Profit so far: {}. Market day {}, the next in {} min of travel.",
                        t.rank(),
                        t.profit,
                        t.day,
                        ((DAY - t.clock) / 60.0) as u32 + 1
                    )),
                ]
            }
            P_BUY => match m.here {
                Some(p) => (0..GOODS.len())
                    .map(|i| {
                        let best = (0..t.posts.len()).filter(|&o| o != p).max_by_key(|&o| t.sell_price(o, i));
                        let talk = best.map_or(String::new(), |o| format!(" Last heard: about {} at {}.", t.sell_price(o, i), t.name(o)));
                        Row::action(GOODS[i].name)
                            .detail(format!("{} coin", t.buy_price(p, i)))
                            .description(format!("{} kg a lot, {} aboard ({hold}). Purse {}.{talk}", GOODS[i].weight, t.lots[i], t.purse))
                    })
                    .collect(),
                None => away(),
            },
            P_SELL => {
                let rows: Vec<Row> = aboard(t)
                    .into_iter()
                    .map(|i| {
                        let worth = m.here.map_or(String::from("-"), |p| format!("{} coin", t.sell_price(p, i)));
                        let fresh = if t.fresh[i] < 0.99 { format!(" Freshness {}%.", (t.fresh[i] * 100.0) as u32) } else { String::new() };
                        Row::action(format!("{} x{}", GOODS[i].name, t.lots[i]))
                            .detail(worth)
                            .description(format!("Cost {} a lot. Purse {}.{fresh}", t.cost(i), t.purse))
                    })
                    .collect();
                if rows.is_empty() { alloc::vec![Row::action("The wagon is empty")] } else { rows }
            }
            P_ORDERS => {
                let rows: Vec<Row> = t
                    .orders
                    .iter()
                    .map(|o| {
                        Row::action(format!("{} x{} to {}", GOODS[o.good].name, o.lots, t.name(o.to)))
                            .detail(format!("{} coin", o.pays))
                            .description(format!("By market day {} (today is {}). {} aboard. Choose it at that post to deliver.", o.by, t.day, t.lots[o.good]))
                    })
                    .collect();
                if rows.is_empty() { alloc::vec![Row::action("None yet").description("Orders come once you keep two posts.")] } else { rows }
            }
            P_FOUND => (0..KINDS.len())
                .map(|k| {
                    let list = |sells: bool| {
                        let v: Vec<&str> = GOODS.iter().filter(|x| if sells { x.at[k] < 0.9 } else { x.at[k] >= 1.3 }).map(|x| x.name).collect();
                        v.join(", ")
                    };
                    Row::action(KINDS[k]).description(format!("Cheap here: {}. Wanted: {}.", list(true), list(false)))
                })
                .collect(),
            P_POSTS => {
                let mut rows: Vec<Row> = (0..t.posts.len())
                    .map(|i| Row::action(t.name(i)).detail(if m.here == Some(i) { "here" } else { "" }).description("Set as waypoint."))
                    .collect();
                rows.push(Row::submenu("Close a post"));
                rows
            }
            P_CLOSE => (0..t.posts.len()).map(|i| Row::action(t.name(i)).description("Closes it for good, with its orders.")).collect(),
            _ => Vec::new(),
        }
    }

    fn act(&self, g: &Game<'_>, page: u32, row: usize) -> core::result::Result<Option<String>, &'static str> {
        let mut s = self.shared.borrow_mut();
        let m = &mut s.merchant;
        let (here, wagon) = (m.here, m.wagon);
        let stopped = wagon.is_some_and(|w| w.1);
        let Some(t) = m.trade.as_mut() else { return Ok(None) };
        let at_post = || here.filter(|_| stopped).ok_or("Stop the wagon at a trading post first");
        let said = match page {
            P_MAIN if row == 5 => Some(format!("The wagon now takes {} kg", t.improve()?)),
            P_BUY if row < GOODS.len() => {
                t.buy(at_post()?, row)?;
                None
            }
            P_SELL => match aboard(t).get(row) {
                Some(&good) => {
                    let (rank, cost) = (t.rank(), t.cost(good));
                    let got = t.sell(at_post()?, good)?;
                    if t.lots[good] == 0 {
                        m.news.push(News::Sold { gain: got - cost });
                    }
                    (t.rank() != rank).then(|| format!("You are now known as: {}", t.rank()))
                }
                None => None,
            },
            P_ORDERS if row < t.orders.len() => {
                let pay = t.deliver(row, at_post()?)?;
                m.news.push(News::Delivered);
                Some(format!("Delivered: {pay} coin"))
            }
            P_FOUND if row < KINDS.len() => {
                let (at, _) = wagon.filter(|w| w.1).ok_or("Stop your wagon where the post should be")?;
                let i = t.found(row, [at.x, at.y, at.z])?;
                m.redraw = true;
                m.news.push(News::Founded);
                Some(format!("Opened: {}. Keep posts at least {} m apart.", t.name(i), POST_GAP as u32))
            }
            P_POSTS if row < t.posts.len() => {
                let p = t.posts[row].at;
                g.set_waypoint(Vec3::new(p[0], p[1], p[2])).map_err(|_| "The waypoint couldn't be set")?;
                Some(String::from("Waypoint set"))
            }
            P_CLOSE if row < t.posts.len() => {
                t.close(row);
                m.redraw = true;
                m.here = None;
                Some(String::from("Post closed"))
            }
            _ => return Ok(None),
        };
        m.paid |= matches!(page, P_BUY | P_SELL | P_ORDERS) || (page == P_MAIN && row == 5);
        m.save(g);
        Ok(said)
    }
}

fn aboard(t: &Trade) -> Vec<usize> {
    (0..GOODS.len()).filter(|&i| t.lots[i] > 0).collect()
}

fn away() -> Vec<Row> {
    alloc::vec![Row::action("No trading post here").description("Bring the wagon to one of your posts, or found one where you stand.")]
}

impl MenuHandler for TradeMenu {
    fn open(&mut self, g: &Game<'_>) -> Result<Page> {
        let mut s = self.shared.borrow_mut();
        s.merchant.load(g);
        Ok(Page::new(P_MAIN, "Merchant's Road", Self::rows(&s.merchant, P_MAIN)))
    }

    fn event(&mut self, g: &Game<'_>, menu: &mut Menu, event: Event) -> Result<()> {
        let Event::Selected { page, row } = event else { return Ok(()) };
        let next = match (page, row) {
            (P_MAIN, 0) => Some((P_BUY, "Buy goods")),
            (P_MAIN, 1) => Some((P_SELL, "Sell cargo")),
            (P_MAIN, 2) => Some((P_ORDERS, "Orders")),
            (P_MAIN, 3) => Some((P_POSTS, "Trading posts")),
            (P_MAIN, 4) => Some((P_FOUND, "Found a post here")),
            (P_POSTS, r) if self.shared.borrow().merchant.trade.as_ref().is_some_and(|t| r == t.posts.len()) => Some((P_CLOSE, "Close a post")),
            _ => None,
        };
        if let Some((id, title)) = next {
            let rows = Self::rows(&self.shared.borrow().merchant, id);
            menu.push(Page::new(id, title, rows));
            return Ok(());
        }
        match self.act(g, page, row) {
            Ok(Some(said)) => g.notify(&said)?,
            Ok(None) => {}
            Err(why) => g.notify(why)?,
        }
        Ok(())
    }

    /// Prices, cargo and purse are shown as they stand.
    fn tick(&mut self, _: &Game<'_>, menu: &mut Menu) {
        let Some(id) = menu.page().map(|p| p.id) else { return };
        let rows = Self::rows(&self.shared.borrow().merchant, id);
        if let Some(p) = menu.page_mut().filter(|p| p.rows != rows) {
            p.set_rows(rows);
        }
    }
}
