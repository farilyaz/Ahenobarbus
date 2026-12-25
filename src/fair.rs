//! Every agent gets a fair share of the CPU, and a part of it always stays free for you.
//! What one agent does not use goes to the others. macOS cannot give a program a fixed
//! percentage, so jobs of an agent far above its share move to the slower cores.
use crate::{
    mac::Id,
    policy::{Cause, Health, State},
};
use std::collections::HashMap;

/// Percent of the whole Mac that jobs leave free.
const RESERVE: f32 = 20.0;
/// Below this the jobs would not fill the Mac at full speed either.
const ROOM: f32 = 50.0;
/// Percent of the Mac an agent's jobs must use to count as working.
const WORKING: f32 = 2.0;

/// The most each agent may use. `used`: what each program uses now, and for how many
/// agents. `others`: everything else.
fn limit(others: f32, used: &[(f32, usize)]) -> f32 {
    let mut used = used.to_vec();
    let each = |u: &(f32, usize)| u.0 / u.1 as f32;
    used.sort_by(|a, b| each(a).total_cmp(&each(b)));
    let mut left = (100.0 - RESERVE - others).max(0.0);
    let mut agents: usize = used.iter().map(|u| u.1).sum();
    for u in used {
        let most = left / agents as f32;
        if each(&u) > most {
            return most;
        }
        left -= u.0; // It needs less, so the rest is for the others.
        agents -= u.1;
    }
    100.0
}

/// What the jobs of one agent use, in percent of the Mac.
#[derive(Clone, Copy)]
pub struct Use {
    pub all: f32,
    /// Without those that are on the slower cores already.
    pub full_speed: f32,
    /// Conversations that work at the same time. Each counts as one agent.
    pub agents: usize,
}

#[derive(Default)]
pub struct Fair {
    total: f32,
    used: HashMap<Id, Use>,
    /// What each one takes at full speed. Holding a job back does not make its agent a small one.
    wants: HashMap<Id, f32>,
    /// How long there has been room, or only one agent, in checks.
    room: u32,
    /// How long the CPU was not full, in checks.
    fine: u32,
    /// One core, in percent of the Mac.
    core: f32,
    /// Which part of the cores is fast.
    fast: f32,
    pub limit: f32,
}

impl Fair {
    pub fn new(cores: usize, fast: usize) -> Self {
        let cores = cores.max(1);
        Self { core: 100.0 / cores as f32, fast: fast.min(cores) as f32 / cores as f32, ..Self::default() }
    }
    /// Once per second, with the CPU use of the Mac and of each agent's jobs in percent.
    /// `behind`: some jobs already use the slower cores.
    pub fn state(&mut self, total: u32, now: &HashMap<Id, Use>, untouched: f64, behind: bool) -> Option<State> {
        self.total += (total as f32 - self.total) * 0.3;
        self.used.retain(|id, _| now.contains_key(id));
        self.wants.retain(|id, _| now.contains_key(id));
        for (id, use_now) in now {
            let was = self.used.entry(*id).or_insert(*use_now);
            was.all += (use_now.all - was.all) * 0.3;
            was.full_speed += (use_now.full_speed - was.full_speed) * 0.3;
            was.agents = use_now.agents.max(1);
            let wants = self.wants.entry(*id).or_insert(was.all);
            let held_back = was.all > was.full_speed + 0.1;
            *wants = if held_back { wants.max(was.all) } else { was.all.max(*wants + (was.all - *wants) * 0.1) };
        }
        let used: Vec<_> = self.used.values().map(|u| (u.all, u.agents)).collect();
        self.limit = limit((self.total - used.iter().map(|u| u.0).sum::<f32>()).max(0.0), &used);
        let working = self.working();
        // Also when your own apps fill the Mac, each agent may keep one core busy.
        self.limit = self.limit.max(self.core.min((100.0 - RESERVE) / self.agents().max(1) as f32));
        self.room = if self.total < ROOM || working < 2 { self.room + 1 } else { 0 };
        self.fine = if self.total > 100.0 - RESERVE { 0 } else { self.fine + 1 };
        let s = |cause| Some(State { health: Health::Strained, cause, why: "every agent gets a fair share" });
        if untouched >= 300.0 {
            None
        } else if working >= 2 && self.total > 100.0 - RESERVE && self.used.keys().any(|id| self.over(*id)) {
            s(Cause::Fair)
        } else if behind && self.room < 15 && self.fine < crate::policy::FINE {
            s(Cause::Behind)
        } else {
            None
        }
    }
    pub fn working(&self) -> usize {
        self.used.values().filter(|u| u.all >= WORKING).count()
    }
    /// The same, with every conversation.
    fn agents(&self) -> usize {
        self.used.values().filter(|u| u.all >= WORKING).map(|u| u.agents).sum()
    }
    /// Does this agent use less than half of what an even split would give it?
    pub fn light(&self, agent: Id) -> bool {
        let working = self.working();
        let all: f32 = self.used.values().map(|u| u.all).sum();
        let even = (100.0 - RESERVE - (self.total - all).max(0.0)).max(0.0) / self.agents().max(1) as f32;
        working >= 2
            && self.used.get(&agent).is_some_and(|u| self.wants.get(&agent).unwrap_or(&u.all) < &(even * u.agents as f32 / 2.0))
    }
    /// One of its jobs just moved to the slower cores. Only as many move as it takes.
    /// True if that is not enough yet.
    pub fn moved(&mut self, agent: Id, percent: f32) -> bool {
        let most = self.most();
        self.used.get_mut(&agent).is_some_and(|u| {
            u.full_speed -= percent;
            u.full_speed > most * u.agents as f32
        })
    }
    /// What the jobs of one agent may use at full speed. They may fill its share of the fast
    /// cores, and the others work on the slower ones. An even share of all cores would leave
    /// the fast ones full, and everyone else waiting for them.
    fn most(&self) -> f32 {
        (self.limit * self.fast).max(self.core)
    }
    /// Does this agent use clearly more than that?
    pub fn over(&self, agent: Id) -> bool {
        self.used.get(&agent).is_some_and(|u| u.full_speed > self.most() * u.agents as f32 * 1.1 + 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(n: f32) -> Use {
        Use { all: n, full_speed: n, agents: 1 }
    }
    fn id(n: i32) -> Id {
        Id { pid: n, start: 1 }
    }

    #[test]
    fn five_agents_share_what_is_left_and_unused_shares_go_to_the_others() {
        let one = |used: &[f32]| used.iter().map(|u| (*u, 1)).collect::<Vec<_>>();
        // 20% other programs and 20% free leave 60% for five agents.
        assert_eq!(limit(20.0, &one(&[16.0; 5])), 12.0);
        assert_eq!(limit(20.0, &one(&[2.0, 2.0, 2.0, 2.0, 70.0])), 52.0);
        assert_eq!(limit(20.0, &one(&[10.0, 10.0])), 100.0, "enough for all, so no limit");
        assert_eq!(limit(95.0, &one(&[3.0, 2.0])), 0.0);
        assert_eq!(limit(0.0, &[]), 100.0);
        // Four conversations in one program, next to a single agent.
        assert_eq!(limit(0.0, &[(70.0, 4), (30.0, 1)]), 16.0);
    }
    #[test]
    fn only_the_greedy_one_has_to_give_way() {
        let mut f = Fair::new(8, 8);
        let now = HashMap::from([(id(1), all(80.0)), (id(2), all(10.0)), (id(3), all(0.0))]);
        assert_eq!(f.state(95, &now, 1.0, false), None, "a short burst is free");
        (0..20).for_each(|_| _ = f.state(95, &now, 1.0, false));
        assert_eq!(f.state(95, &now, 1.0, false).unwrap().cause, Cause::Fair);
        assert!(f.over(id(1)) && !f.over(id(2)) && !f.over(id(3)));
        assert!(f.light(id(2)) && !f.light(id(1)));
        let mut some = f;
        assert!(some.moved(id(1), 5.0), "not enough yet");
        assert!(!some.moved(id(1), 15.0) && !some.over(id(1)), "the rest may stay");
        let mut f = some;
        // On the slower cores it uses less. It stays there while both work.
        let now = HashMap::from([(id(1), Use { all: 48.0, full_speed: 10.0, agents: 1 }), (id(2), all(12.0))]);
        (0..40).for_each(|_| _ = f.state(65, &now, 1.0, true));
        assert_eq!(f.state(65, &now, 1.0, true).unwrap().cause, Cause::Behind);
        assert_eq!(f.state(65, &now, 400.0, true), None, "nobody is there to keep it free for");
        // The other one is done, so it gets everything.
        let now = HashMap::from([(id(1), all(48.0))]);
        (0..16).for_each(|_| _ = f.state(55, &now, 1.0, true));
        assert_eq!(f.state(55, &now, 1.0, true), None);
    }
    #[test]
    fn everyone_keeps_a_core_when_your_apps_need_a_lot() {
        let mut f = Fair::new(8, 4);
        let now = HashMap::from([(id(1), all(12.5)), (id(2), all(25.0))]);
        (0..40).for_each(|_| _ = f.state(100, &now, 1.0, false));
        assert_eq!(f.limit, 12.5);
        assert!(!f.over(id(1)) && f.over(id(2)));
        // Two agents, with 80% to share. Four of eight cores are fast.
        let mut f = Fair::new(8, 4);
        let now = HashMap::from([(id(1), all(12.5)), (id(2), all(87.5))]);
        (0..40).for_each(|_| _ = f.state(100, &now, 1.0, false));
        assert!(f.over(id(2)) && (0..4).all(|_| f.moved(id(2), 12.5)));
        assert!(!f.moved(id(2), 12.5), "two of its seven stay, so one fast core is free");
    }
    #[test]
    fn every_conversation_counts_as_an_agent() {
        let mut f = Fair::new(8, 8);
        let now = HashMap::from([(id(1), Use { agents: 4, ..all(62.0) }), (id(2), all(37.0))]);
        (0..40).for_each(|_| _ = f.state(100, &now, 1.0, false));
        assert!(f.over(id(2)) && !f.over(id(1)), "four agents may use more than one");
        let now = HashMap::from([(id(1), all(62.0)), (id(2), all(37.0))]);
        (0..40).for_each(|_| _ = f.state(100, &now, 1.0, false));
        assert!(f.over(id(1)) && !f.over(id(2)), "and it goes back when they are done");
    }
    #[test]
    fn a_job_that_was_slowed_does_not_look_small() {
        let mut f = Fair::new(8, 4);
        let now = HashMap::from([(id(1), all(50.0)), (id(2), all(40.0)), (id(3), all(3.0))]);
        (0..40).for_each(|_| _ = f.state(98, &now, 1.0, false));
        assert!(!f.light(id(2)) && f.light(id(3)));
        // On the slower cores it gets little. That is no reason to bring it back.
        let now = HashMap::from([(id(1), all(50.0)), (id(2), Use { full_speed: 0.0, ..all(4.0) }), (id(3), all(3.0))]);
        (0..300).for_each(|_| {
            f.state(70, &now, 1.0, true);
            assert!(!f.light(id(2)) && f.light(id(3)));
        });
        // At full speed it really uses little now.
        let now = HashMap::from([(id(1), all(50.0)), (id(2), all(4.0)), (id(3), all(3.0))]);
        (0..60).for_each(|_| _ = f.state(70, &now, 1.0, true));
        assert!(f.light(id(2)));
    }
    #[test]
    fn one_agent_alone_may_use_the_mac() {
        let mut f = Fair::new(8, 8);
        let now = HashMap::from([(id(1), all(95.0))]);
        assert!((0..50).all(|_| f.state(100, &now, 1.0, false).is_none()));
    }
}
