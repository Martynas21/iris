//! Shows the TV's tab on a TV over the network, with Google Cast. All of it goes through the
//! browser's `Cast` domain, which is experimental.
//!
//! One task compares what's wanted with what's going on, so that starting, stopping and changing
//! tabs can't get in each other's way. It has a connection of its own, and only ever one: a browser
//! can crash when two of them use the domain.

use std::{future::pending, time::Duration};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, de::IgnoredAny};
use serde_json::json;
use tokio::{
    sync::{mpsc, watch},
    time::{Instant, sleep, sleep_until, timeout},
};

use super::{
    devtools::{Connection, DevTools, Event, TargetId},
    script::{FullscreenChange, PageAction},
};
use crate::protocol::{Cast, CastState};

/// How long TVs are looked for after a phone last asked for them.
const LOOK_TIME: Duration = Duration::from_secs(10);

/// How long a chosen TV gets to be found.
const FIND_TIMEOUT: Duration = Duration::from_secs(15);

/// The browser itself gives up after a minute, for example if nobody answers a question on the TV.
const START_TIMEOUT: Duration = Duration::from_secs(65);

/// How long a TV may seem to be gone, as it does for a moment when the tab changes.
const GRACE: Duration = Duration::from_secs(2);

/// How long the browser gets to notice that a connection has ended, before the next one.
const PAUSE: Duration = Duration::from_millis(300);

/// How long a TV gets to end a cast.
const STOP_TIMEOUT: Duration = Duration::from_secs(5);

/// Tells the task what's wanted, and what has come of it.
#[derive(Debug)]
pub struct Caster {
    goal: watch::Sender<Goal>,
    progress: watch::Receiver<Progress>,
}

#[derive(Clone, Debug)]
struct Goal {
    /// The one that's shown, whether or not it's cast.
    tab: TargetId,
    tv: Option<Choice>,
    /// Counts the choices.
    choices: u64,
    look_until: Option<Instant>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Choice {
    name: String,
    /// Tells apart two attempts with the same TV.
    number: u64,
}

#[derive(Debug, Default)]
struct Progress {
    tvs: Vec<String>,
    /// What came of a choice, by its number.
    outcome: Option<(u64, Outcome)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    /// The TV shows this tab.
    On(TargetId),
    Lost,
    Failed,
}

impl Goal {
    fn state(&self, progress: &Progress) -> Option<CastState> {
        let choice = self.tv.as_ref()?;
        let outcome = progress.outcome.as_ref();
        let outcome = outcome.filter(|(number, _)| *number == choice.number);
        Some(match outcome.map(|(_, outcome)| outcome) {
            Some(Outcome::On(tab)) if *tab == self.tab => CastState::On,
            Some(Outcome::Lost) => CastState::Lost,
            Some(Outcome::Failed) => CastState::Failed,
            _ => CastState::Connecting,
        })
    }

    fn is_looking(&self) -> bool {
        self.look_until.is_some_and(|until| Instant::now() < until)
    }
}

impl Caster {
    pub fn new(devtools: DevTools, tab: TargetId) -> Self {
        let (goal, goals) = watch::channel(Goal {
            tab,
            tv: None,
            choices: 0,
            look_until: None,
        });
        let (sender, progress) = watch::channel(Progress::default());
        let worker = Worker {
            devtools,
            goals,
            progress: sender,
            link: None,
            casting: None,
        };
        tokio::spawn(worker.run());
        Self { goal, progress }
    }

    /// The TVs found so far. Goes on looking for a while.
    pub fn tvs(&self) -> Vec<String> {
        let until = Instant::now() + LOOK_TIME;
        self.goal.send_modify(|goal| goal.look_until = Some(until));
        self.progress.borrow().tvs.clone()
    }

    /// Notes which tab is shown, for the TV to follow.
    pub fn follow(&self, tab: &TargetId) {
        self.goal.send_if_modified(|goal| {
            let is_new = goal.tab != *tab;
            goal.tab = tab.clone();
            is_new
        });
    }

    /// Starts connecting to a TV, without waiting for it.
    pub fn start(&self, name: String) {
        self.goal.send_modify(|goal| {
            goal.choices += 1;
            let number = goal.choices;
            goal.tv = Some(Choice { name, number });
        });
    }

    pub fn stop(&self) {
        self.goal.send_modify(|goal| goal.tv = None);
    }

    /// The chosen TV and how it's going, if there is one.
    pub fn cast(&self) -> Option<Cast> {
        let goal = self.goal.borrow();
        let state = goal.state(&self.progress.borrow())?;
        let tv = goal.tv.as_ref()?.name.clone();
        Some(Cast { tv, state })
    }

    /// Whether a TV was chosen that doesn't show the tab, or not yet.
    pub fn is_missing(&self) -> bool {
        self.cast().is_some_and(|cast| cast.state != CastState::On)
    }

    pub fn is(&self, state: CastState) -> bool {
        self.cast().is_some_and(|cast| cast.state == state)
    }

    /// Waits until the shown tab is on the TV, or won't be.
    pub async fn settled(&self) {
        let mut progress = self.progress.clone();
        // An error means that the task has ended, so there's nothing to wait for.
        let _ = progress
            .wait_for(|progress| self.goal.borrow().state(progress) != Some(CastState::Connecting))
            .await;
    }
}

struct Worker {
    devtools: DevTools,
    goals: watch::Receiver<Goal>,
    progress: watch::Sender<Progress>,
    link: Option<Link>,
    /// The TV that shows one of Iris's tabs.
    casting: Option<String>,
}

/// The one connection that uses the `Cast` domain. A tab can only be cast through its own.
struct Link {
    tab: TargetId,
    connection: Connection,
    events: mpsc::UnboundedReceiver<Event>,
    sinks: Vec<Sink>,
}

/// A TV, or another way to reach the same one.
#[derive(Debug, Deserialize)]
struct Sink {
    id: String,
    name: String,
    /// What it shows, if that was started from any browser with the same profile.
    session: Option<String>,
}

impl Sink {
    /// Others, found with DIAL, can only open apps of their own.
    fn can_show_tabs(&self) -> bool {
        self.id.starts_with("cast:")
    }
}

#[derive(Debug, Deserialize)]
struct SinksUpdated {
    sinks: Vec<Sink>,
}

impl Worker {
    async fn run(mut self) {
        // Ends together with the session.
        while self.goals.has_changed().is_ok() {
            self.step().await;
        }
    }

    /// Moves one step closer to the goal, or waits for something to change.
    async fn step(&mut self) {
        let goal = self.goals.borrow_and_update().clone();
        let state = goal.state(&self.progress.borrow());
        let is_wanted = matches!(state, Some(CastState::Connecting | CastState::On));
        let choice = goal.tv.clone().filter(|_| is_wanted);

        // Another tab, or TV, comes only after the last one has ended. The browser would replace it by
        // itself, but the two can share a session on the TV, which the old one then ends for both.
        if let Some(tv) = &self.casting
            && state != Some(CastState::On)
        {
            let tv = tv.clone();
            if let Err(error) = self.stop(&goal.tab, &tv).await {
                eprintln!("could not stop casting to {tv}: {error:#}");
            }
            self.casting = None;
            return;
        }
        if choice.is_none() && !goal.is_looking() {
            self.link = None;
            self.progress.send_modify(|progress| progress.tvs.clear());
            let _ = self.goals.changed().await;
            return;
        }
        if let Err(error) = self.connect(&goal.tab).await {
            match &choice {
                Some(choice) => self.give_up(choice, &error),
                // Whatever replaces a closed tab is announced soon.
                None => sleep(PAUSE).await,
            }
            return;
        }
        match choice {
            Some(choice) if state == Some(CastState::Connecting) => {
                if let Err(error) = self.start(&choice, &goal.tab).await {
                    self.give_up(&choice, &error);
                }
            }
            Some(choice) => self.watch(&choice).await,
            None => {
                let until = goal.look_until.unwrap_or_else(Instant::now);
                tokio::select! {
                    () = sleep_until(until) => {}
                    _ = self.goals.changed() => {}
                    event = next_event(&mut self.link) => match event {
                        Some(event) => self.take_in(event),
                        None => self.link = None,
                    },
                }
            }
        }
    }

    fn give_up(&mut self, choice: &Choice, error: &anyhow::Error) {
        eprintln!("could not cast to {}: {error:#}", choice.name);
        let was_on = matches!(&self.progress.borrow().outcome,
            Some((number, Outcome::On(_))) if *number == choice.number);
        if was_on {
            self.lose(choice);
        } else {
            self.report(choice, Outcome::Failed);
        }
    }

    fn report(&self, choice: &Choice, outcome: Outcome) {
        let outcome = Some((choice.number, outcome));
        self.progress
            .send_modify(|progress| progress.outcome = outcome);
    }

    /// Connects to a tab and has it look for TVs. Leaving a connection doesn't end its cast.
    async fn connect(&mut self, tab: &TargetId) -> Result<()> {
        if let Some(link) = &self.link {
            if link.tab == *tab && !link.connection.is_closed() {
                return Ok(());
            }
            self.link = None;
            sleep(PAUSE).await;
        }
        let (connection, events) = self.devtools.tab_with_events(tab).await?;
        connection.run("Cast.enable", json!({})).await?;
        self.link = Some(Link {
            tab: tab.clone(),
            connection,
            events,
            sinks: Vec::new(),
        });
        Ok(())
    }

    fn take_in(&mut self, event: Event) {
        if event.method != "Cast.sinksUpdated" {
            return;
        }
        let Ok(SinksUpdated { sinks }) = serde_json::from_value(event.params) else {
            return;
        };
        let mut tvs: Vec<_> = sinks
            .iter()
            .filter(|sink| sink.can_show_tabs())
            .map(|sink| sink.name.clone())
            .collect();
        tvs.sort();
        tvs.dedup();
        self.progress.send_modify(|progress| progress.tvs = tvs);
        if let Some(link) = &mut self.link {
            link.sinks = sinks;
        }
    }

    /// Waits for a TV to be found. The browser picks the first one with the name, so that has to be
    /// the one that can show a tab, and the only one.
    async fn find(&mut self, tv: &str) -> Result<()> {
        loop {
            let sinks = self.link.iter().flat_map(|link| &link.sinks);
            let named: Vec<_> = sinks.filter(|sink| sink.name == tv).collect();
            if named.iter().filter(|sink| sink.can_show_tabs()).count() > 1 {
                bail!("several TVs have that name; rename one of them");
            }
            if named.first().is_some_and(|sink| sink.can_show_tabs()) {
                return Ok(());
            }
            let event = next_event(&mut self.link).await;
            self.take_in(event.context("the tab was closed")?);
        }
    }

    async fn start(&mut self, choice: &Choice, tab: &TargetId) -> Result<()> {
        let mut goals = self.goals.clone();
        let has_changed =
            goals.wait_for(|goal| goal.tab != *tab || goal.tv.as_ref() != Some(choice));
        tokio::select! {
            found = timeout(FIND_TIMEOUT, self.find(&choice.name)) => {
                found.context("the TV was not found")??;
            }
            // Something else is wanted by now.
            _ = has_changed => return Ok(()),
        }
        let link = self.link.as_ref().context("the tab was closed")?;
        // This isn't interrupted, because the browser would go on with it all the same. If nobody
        // wants it any more once it's done, the next step undoes it.
        let params = json!({ "sinkName": choice.name });
        link.connection
            .call_within::<IgnoredAny>(START_TIMEOUT, "Cast.startTabMirroring", params)
            .await?;
        self.casting = Some(choice.name.clone());
        self.report(choice, Outcome::On(tab.clone()));
        Ok(())
    }

    /// Waits until something else is wanted, or the TV is lost.
    async fn watch(&mut self, choice: &Choice) {
        // What was sent before the TV was on is out of date.
        while let Some(event) = self
            .link
            .as_mut()
            .and_then(|link| link.events.try_recv().ok())
        {
            self.take_in(event);
        }
        let mut gone_since = None;
        loop {
            if self.is_busy(&choice.name) {
                gone_since = None;
            } else {
                gone_since.get_or_insert_with(Instant::now);
            }
            let is_lost = async {
                match gone_since {
                    Some(since) => sleep_until(since + GRACE).await,
                    None => pending().await,
                }
            };
            let event = tokio::select! {
                _ = self.goals.changed() => return,
                () = is_lost => {
                    eprintln!("{} stopped showing the tab", choice.name);
                    return self.lose(choice);
                }
                event = next_event(&mut self.link) => event,
            };
            let Some(event) = event else {
                // The tab has closed. If another takes its place, that's what is cast next.
                if timeout(GRACE, self.goals.changed()).await.is_err() {
                    eprintln!("the tab on {} was closed", choice.name);
                    self.lose(choice);
                }
                return;
            };
            self.take_in(event);
        }
    }

    fn lose(&mut self, choice: &Choice) {
        self.casting = None;
        // The sound would go on from the computer, and phones may be locked.
        if let Some(link) = &self.link {
            for action in [
                PageAction::Pause,
                PageAction::Fullscreen(FullscreenChange::Leave),
            ] {
                let params = json!({ "expression": action.to_string() });
                let _ = link.connection.send("Runtime.evaluate", params);
            }
        }
        self.report(choice, Outcome::Lost);
    }

    /// Whether the TV has a session with this browser, or one that the browser can see.
    fn is_busy(&self, tv: &str) -> bool {
        let sinks = self.link.iter().flat_map(|link| &link.sinks);
        let mut named = sinks.filter(|sink| sink.name == tv && sink.can_show_tabs());
        named.any(|sink| sink.session.is_some())
    }

    /// Ends the cast, and waits until it's over.
    async fn stop(&mut self, tab: &TargetId, tv: &str) -> Result<()> {
        if self
            .link
            .as_ref()
            .is_none_or(|link| link.connection.is_closed())
        {
            self.connect(tab).await?;
        }
        timeout(FIND_TIMEOUT, self.find(tv))
            .await
            .context("the TV was not found")??;
        let link = self.link.as_ref().context("the tab was closed")?;
        let params = json!({ "sinkName": tv });
        let stopped = link.connection.run("Cast.stopCasting", params).await;
        let is_over = async {
            while self.is_busy(tv) {
                let event = next_event(&mut self.link).await;
                self.take_in(event.context("the tab was closed")?);
            }
            Ok(())
        };
        match timeout(STOP_TIMEOUT, is_over).await {
            // It had ended by itself, for example together with its tab.
            Ok(result) => result,
            Err(_) => stopped.and_then(|()| bail!("the TV did not end it")),
        }
    }
}

/// None if the connection has ended.
async fn next_event(link: &mut Option<Link>) -> Option<Event> {
    link.as_mut()?.events.recv().await
}
