//! The Discord side: commands, menu and button clicks.
//!
//! Many people use the bot at once. Each change to a game happens in one short
//! step under the store's lock, which is never held while waiting on Discord or
//! while ZChess is thinking.

use crate::engine::{self, Level};
use crate::game::{End, Game, IllegalMove, Player, Table};
use crate::store::Store;
use crate::view::{self, View};
use serenity::all::*;
use serenity::async_trait;
use shakmaty::{Color, Move, uci::UciMove};
use std::sync::{Arc, Mutex, MutexGuard, atomic::{AtomicBool, Ordering}};
use tokio::sync::Semaphore;

pub struct Bot {
    channel: ChannelId,
    store: Mutex<Store>,
    /// Limits how many games ZChess thinks about at the same moment.
    thinking: Semaphore,
    started: AtomicBool,
}

const NO_GAME: &str = "You have no game right now. Start one with `/play`!";
const BUSY: &str = "You already have a game going. `/board` shows it, and **Resign** ends it.";
const STALE: &str = "That board is out of date. `/board` shows the latest one.";

/// A change made to a game, ready to show.
#[derive(Debug)]
pub struct Shown {
    pub game: Game,
    pub end: Option<End>,
}

impl Bot {
    pub fn new(channel: u64, store: Store) -> Bot {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        Bot {
            channel: ChannelId::new(channel),
            store: Mutex::new(store),
            thinking: Semaphore::new(cores),
            started: AtomicBool::new(false),
        }
    }

    fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts a game, unless either person is already playing.
    pub fn start(&self, white: Player, black: Player) -> Result<Game, String> {
        let mut store = self.store();
        for p in [white, black] {
            if let Player::Human(id) = p
                && store.of(id).is_some()
            {
                return Err(format!("<@{id}> is already in a game."));
            }
        }
        let game = Game::new(store.new_id(), white, black);
        store.put(game.clone());
        Ok(game)
    }

    /// Plays a move for `who`. `turn`, when given, must match the board they clicked.
    pub fn play(
        &self,
        id: u64,
        who: Player,
        turn: Option<usize>,
        read: impl FnOnce(&Table) -> Result<Move, IllegalMove>,
    ) -> Result<Shown, &'static str> {
        let mut store = self.store();
        let mut game = store.get(id).cloned().ok_or("That game is over. `/play` starts a new one!")?;
        if game.white != who && game.black != who {
            return Err("This isn't your game, but you can start one with `/play`!");
        }
        if turn.is_some_and(|t| t != game.moves.len()) {
            return Err(STALE);
        }
        if game.to_move() != who {
            return Err("Hold on, it's not your turn yet!");
        }
        let m = read(&game.table()).map_err(|_| {
            "That move isn't possible here. Try something like `e4`, `Nf3` or `e2e4`, or use the menus under the board."
        })?;
        let end = game.play(m);
        match end {
            Some(_) => store.remove(id),
            None => store.put(game.clone()),
        }
        Ok(Shown { game, end })
    }

    /// Ends a game if `rule` allows it.
    fn finish(&self, id: u64, rule: impl FnOnce(&Game) -> Option<End>) -> Option<Shown> {
        let mut store = self.store();
        let game = store.get(id)?.clone();
        let end = rule(&game)?;
        store.remove(id);
        Some(Shown { game, end: Some(end) })
    }

    /// Lets ZChess reply. `None` means the game ended while it was thinking.
    pub async fn engine_turn(&self, game: &Game) -> Option<Shown> {
        let who = game.to_move();
        let Player::Engine(level) = who else { return None };
        let chosen = {
            let _permit = self.thinking.acquire().await.ok()?;
            let copy = game.clone();
            tokio::task::spawn_blocking(move || {
                let t = copy.table();
                engine::choose(&t.pos, &t.hashes, level)
            })
            .await
            .ok()??
            .0
        };
        match self.play(game.id, who, Some(game.moves.len()), |_| Ok(chosen)) {
            Ok(shown) => Some(shown),
            // It was already answered elsewhere, so show how the game stands.
            Err(_) => self.store().get(game.id).cloned().map(|game| Shown { game, end: None }),
        }
    }

    fn remember(&self, id: u64, message: MessageId) {
        self.store().update(id, |g| g.message = Some(message.get()));
    }

    /// Redraws a game's message without an interaction to reply to.
    async fn redraw(&self, ctx: &Context, shown: &Shown) {
        let Some(message) = shown.game.message else { return };
        let v = view::board(&shown.game, shown.end, None);
        let edit = EditMessage::new()
            .content(v.content)
            .embed(v.embed)
            .components(v.rows)
            .attachments(EditAttachments::new().add(picture(v.png)));
        log(self.channel.edit_message(&ctx.http, message, edit).await);
    }

    async fn delete(&self, ctx: &Context, message: Option<u64>) {
        if let Some(m) = message {
            // It may already be gone, which is fine.
            let _ = self.channel.delete_message(&ctx.http, m).await;
        }
    }

    async fn command(&self, ctx: &Context, c: &CommandInteraction) -> serenity::Result<()> {
        let me = c.user.id.get();
        if c.data.name == "help" {
            let (embed, rows) = view::help();
            let m = CreateInteractionResponseMessage::new().embed(embed).components(rows);
            return c.create_response(ctx, CreateInteractionResponse::Message(m)).await;
        }
        if c.channel_id != self.channel {
            return c.create_response(ctx, private(self.elsewhere())).await;
        }
        let text = |name: &str| {
            c.data.options.iter().find(|o| o.name == name).and_then(|o| o.value.as_str())
        };
        match c.data.name.as_str() {
            "play" => {
                let friend = c.data.options.iter().find_map(|o| o.value.as_user_id());
                let level = text("level").and_then(Level::parse).unwrap_or(Level::Medium);
                match friend {
                    Some(f) if f != ctx.cache.current_user().id => {
                        let is_bot = c.data.resolved.users.get(&f).is_some_and(|u| u.bot);
                        let reply = self.challenge(me, f.get(), is_bot);
                        c.create_response(ctx, reply).await
                    }
                    _ => match self.start(Player::Human(me), Player::Engine(level)) {
                        Err(_) => c.create_response(ctx, private(BUSY)).await,
                        Ok(game) => {
                            c.create_response(ctx, fresh(view::board(&game, None, None))).await?;
                            self.remember(game.id, c.get_response(ctx).await?.id);
                            Ok(())
                        }
                    },
                }
            }
            "board" => {
                let Some(game) = self.store().of(me).cloned() else {
                    return c.create_response(ctx, private(NO_GAME)).await;
                };
                self.repost(ctx, c, Shown { game, end: None }).await
            }
            "move" => {
                let Some(id) = self.store().of(me).map(|g| g.id) else {
                    return c.create_response(ctx, private(NO_GAME)).await;
                };
                let typed = text("move").unwrap_or_default();
                match self.play(id, Player::Human(me), None, |t| t.parse(typed)) {
                    Err(why) => c.create_response(ctx, private(why)).await,
                    Ok(shown) => self.repost(ctx, c, shown).await,
                }
            }
            _ => Ok(()),
        }
    }

    /// Answers a command with the board, replacing the game's older message.
    async fn repost(&self, ctx: &Context, c: &CommandInteraction, shown: Shown) -> serenity::Result<()> {
        c.create_response(ctx, fresh(view::board(&shown.game, shown.end, None))).await?;
        let new = c.get_response(ctx).await?.id;
        self.remember(shown.game.id, new);
        self.delete(ctx, shown.game.message).await;
        if shown.end.is_none()
            && let Some(reply) = self.engine_turn(&shown.game).await
        {
            c.edit_response(ctx, edited(view::board(&reply.game, reply.end, None))).await?;
        }
        Ok(())
    }

    fn challenge(&self, from: u64, to: u64, is_bot: bool) -> CreateInteractionResponse {
        if from == to {
            return private("Playing yourself is a guaranteed loss! Pick a friend, or just use `/play`.");
        }
        if is_bot {
            return private("That bot doesn't know chess. `/play` on its own is against me!");
        }
        {
            let store = self.store();
            if store.of(from).is_some() {
                return private(BUSY);
            }
            if store.of(to).is_some() {
                return private(format!("<@{to}> is in the middle of a game. Try again soon!"));
            }
        }
        let (text, rows) = view::challenge(from, to);
        CreateInteractionResponse::Message(
            CreateInteractionResponseMessage::new()
                .content(text)
                .components(rows)
                .allowed_mentions(CreateAllowedMentions::new().users([UserId::new(to)])),
        )
    }

    fn elsewhere(&self) -> String {
        format!("Chess happens in <#{}>. See you there!", self.channel)
    }

    /// Starts a game against ZChess from a button.
    async fn start_from_button(
        &self,
        ctx: &Context,
        c: &ComponentInteraction,
        level: Level,
        color: Color,
    ) -> serenity::Result<()> {
        let (me, bot) = (Player::Human(c.user.id.get()), Player::Engine(level));
        let (white, black) = if color.is_white() { (me, bot) } else { (bot, me) };
        let Ok(game) = self.start(white, black) else {
            return c.create_response(ctx, private(BUSY)).await;
        };
        c.create_response(ctx, fresh(view::board(&game, None, None))).await?;
        self.remember(game.id, c.get_response(ctx).await?.id);
        if let Some(reply) = self.engine_turn(&game).await {
            c.edit_response(ctx, edited(view::board(&reply.game, reply.end, None))).await?;
        }
        Ok(())
    }

    async fn component(&self, ctx: &Context, c: &ComponentInteraction) -> serenity::Result<()> {
        let me = c.user.id.get();
        if c.channel_id != self.channel {
            return c.create_response(ctx, private(self.elsewhere())).await;
        }
        let parts: Vec<&str> = c.data.custom_id.split(':').collect();
        let number = |i: usize| parts.get(i).and_then(|p| p.parse::<u64>().ok()).unwrap_or(0);
        let chosen = match &c.data.kind {
            ComponentInteractionDataKind::StringSelect { values } => values.first().map(String::as_str),
            _ => None,
        }
        .unwrap_or_default();
        let id = number(1);

        match parts[0] {
            "piece" => {
                let game = self.store().get(id).cloned();
                let Some(game) = game else {
                    return c.create_response(ctx, private(NO_GAME)).await;
                };
                if !game.has(me) {
                    return c.create_response(ctx, private("This isn't your game, but you can start one with `/play`!")).await;
                }
                if game.to_move() != Player::Human(me) {
                    return c.create_response(ctx, private("Hold on, it's not your turn yet!")).await;
                }
                if game.moves.len() as u64 != number(2) {
                    return c.create_response(ctx, private(STALE)).await;
                }
                c.create_response(ctx, CreateInteractionResponse::Acknowledge).await?;
                c.edit_response(ctx, edited(view::board(&game, None, chosen.parse().ok()))).await?;
                Ok(())
            }
            "move" => {
                let played = self.play(id, Player::Human(me), Some(number(2) as usize), |t| {
                    let uci: UciMove = chosen.parse().map_err(|_| IllegalMove)?;
                    uci.to_move(&t.pos).map_err(|_| IllegalMove)
                });
                let shown = match played {
                    Err(why) => return c.create_response(ctx, private(why)).await,
                    Ok(s) => s,
                };
                c.create_response(ctx, CreateInteractionResponse::Acknowledge).await?;
                if shown.game.against_engine() {
                    c.edit_response(ctx, edited(view::board(&shown.game, shown.end, None))).await?;
                    if shown.end.is_none()
                        && let Some(reply) = self.engine_turn(&shown.game).await
                    {
                        c.edit_response(ctx, edited(view::board(&reply.game, reply.end, None))).await?;
                    }
                } else {
                    // Editing a message pings nobody, so friends get a new one each turn.
                    let v = view::board(&shown.game, shown.end, None);
                    let message = CreateInteractionResponseFollowup::new()
                        .content(v.content)
                        .embed(v.embed)
                        .components(v.rows)
                        .add_file(picture(v.png))
                        .allowed_mentions(CreateAllowedMentions::new().all_users(true));
                    let new = c.create_followup(ctx, message).await?;
                    self.remember(id, new.id);
                    let _ = c.delete_response(ctx).await;
                }
                Ok(())
            }
            "yes" => {
                let (from, to) = (number(1), number(2));
                if me != to {
                    return c.create_response(ctx, private("This challenge isn't for you, but `/play @friend` sends your own!")).await;
                }
                let (mut a, mut b) = (Player::Human(from), Player::Human(to));
                if rand::random() {
                    std::mem::swap(&mut a, &mut b);
                }
                match self.start(a, b) {
                    Err(why) => c.create_response(ctx, private(why)).await,
                    Ok(game) => {
                        self.remember(game.id, c.message.id);
                        let m = message(view::board(&game, None, None));
                        c.create_response(ctx, CreateInteractionResponse::UpdateMessage(m)).await
                    }
                }
            }
            "no" => {
                let (from, to) = (number(1), number(2));
                let text = if me == to {
                    format!("<@{to}> declined the challenge from <@{from}>. Maybe next time!")
                } else if me == from {
                    format!("<@{from}> took back the challenge.")
                } else {
                    return c.create_response(ctx, private("This challenge isn't for you.")).await;
                };
                c.create_response(ctx, replaced(text)).await
            }
            "again" => {
                if me != id {
                    return c.create_response(ctx, private("Start your own game with `/play`!")).await;
                }
                let level = parts.get(2).and_then(|l| Level::parse(l)).unwrap_or(Level::Medium);
                let color = if parts.get(3) == Some(&"black") { Color::Black } else { Color::White };
                self.start_from_button(ctx, c, level, color).await
            }
            "quick" => {
                let level = parts.get(1).and_then(|l| Level::parse(l)).unwrap_or(Level::Medium);
                self.start_from_button(ctx, c, level, Color::White).await
            }
            "rematch" => {
                let (a, b) = (number(1), number(2));
                let other = match me {
                    _ if me == a => b,
                    _ if me == b => a,
                    _ => return c.create_response(ctx, private("Start your own game with `/play`!")).await,
                };
                c.create_response(ctx, self.challenge(me, other, false)).await
            }
            "resign" => {
                if !self.store().get(id).is_some_and(|g| g.has(me)) {
                    return c.create_response(ctx, private("You're not playing in this game.")).await;
                }
                let sure = CreateButton::new(format!("resignyes:{id}"))
                    .label("Yes, resign")
                    .style(ButtonStyle::Danger);
                let m = CreateInteractionResponseMessage::new()
                    .content("Give up this game? Comebacks do happen!")
                    .components(vec![CreateActionRow::Buttons(vec![sure])])
                    .ephemeral(true);
                c.create_response(ctx, CreateInteractionResponse::Message(m)).await
            }
            "resignyes" => match self.finish(id, |g| g.resign(me)) {
                None => c.create_response(ctx, replaced("That game is already over.")).await,
                Some(shown) => {
                    c.create_response(ctx, replaced("You resigned. Good game!")).await?;
                    self.redraw(ctx, &shown).await;
                    Ok(())
                }
            },
            "draw" => self.draw(ctx, c, id, me).await,
            "drawyes" => {
                let shown = self.finish(id, |g| {
                    (g.has(me) && g.draw_offer.is_some_and(|by| by != me)).then_some(End::Agreed)
                });
                match shown {
                    None => c.create_response(ctx, private("There's no draw offer for you to accept.")).await,
                    Some(shown) => {
                        c.create_response(ctx, replaced("🤝 Draw agreed. Good game!")).await?;
                        self.redraw(ctx, &shown).await;
                        Ok(())
                    }
                }
            }
            "drawno" => {
                let mine = self.store().get(id).is_some_and(|g| g.has(me));
                if !mine {
                    return c.create_response(ctx, private("This offer isn't for you.")).await;
                }
                self.store().update(id, |g| g.draw_offer = None);
                c.create_response(ctx, replaced("No draw. The battle goes on!")).await
            }
            _ => Ok(()),
        }
    }

    async fn draw(&self, ctx: &Context, c: &ComponentInteraction, id: u64, me: u64) -> serenity::Result<()> {
        let game = self.store().get(id).cloned().filter(|g| g.has(me));
        let Some(game) = game else {
            return c.create_response(ctx, private("You're not playing in this game.")).await;
        };
        if game.against_engine() {
            if game.to_move() != Player::Human(me) {
                return c.create_response(ctx, private("Ask me again when it's your turn.")).await;
            }
            if game.moves.len() < 30 {
                return c.create_response(ctx, private("A draw already? The fun is just starting!")).await;
            }
            // A quick look at the position, from the person's side.
            let t = game.table();
            let score = engine::choose(&t.pos, &t.hashes, Level::Medium).map_or(0, |(_, s)| s);
            if score < 0 {
                return c.create_response(ctx, private("No thanks, I like my position!")).await;
            }
            let turn = game.moves.len();
            return match self.finish(id, |g| (g.moves.len() == turn).then_some(End::Agreed)) {
                None => c.create_response(ctx, private(STALE)).await,
                Some(s) => {
                    let m = message(view::board(&s.game, s.end, None));
                    c.create_response(ctx, CreateInteractionResponse::UpdateMessage(m)).await
                }
            };
        }
        match game.draw_offer {
            Some(by) if by == me => {
                c.create_response(ctx, private("Your draw offer is still waiting for an answer.")).await
            }
            Some(_) => match self.finish(id, |g| g.draw_offer.is_some().then_some(End::Agreed)) {
                None => c.create_response(ctx, private(STALE)).await,
                Some(s) => {
                    let m = message(view::board(&s.game, s.end, None));
                    c.create_response(ctx, CreateInteractionResponse::UpdateMessage(m)).await
                }
            },
            None => {
                self.store().update(id, |g| g.draw_offer = Some(me));
                let other = match (game.white, game.black) {
                    (Player::Human(a), Player::Human(b)) => if a == me { b } else { a },
                    _ => me,
                };
                let (text, rows) = view::draw_offer(id, me, other);
                let m = CreateInteractionResponseMessage::new()
                    .content(text)
                    .components(rows)
                    .allowed_mentions(CreateAllowedMentions::new().users([UserId::new(other)]));
                c.create_response(ctx, CreateInteractionResponse::Message(m)).await
            }
        }
    }
}

fn picture(png: Vec<u8>) -> CreateAttachment {
    CreateAttachment::bytes(png, "board.png")
}

fn message(v: View) -> CreateInteractionResponseMessage {
    CreateInteractionResponseMessage::new()
        .content(v.content)
        .embed(v.embed)
        .components(v.rows)
        .add_file(picture(v.png))
        .allowed_mentions(CreateAllowedMentions::new().all_users(true))
}

fn fresh(v: View) -> CreateInteractionResponse {
    CreateInteractionResponse::Message(message(v))
}

fn edited(v: View) -> EditInteractionResponse {
    EditInteractionResponse::new()
        .content(v.content)
        .embed(v.embed)
        .components(v.rows)
        .attachments(EditAttachments::new().add(picture(v.png)))
}

/// A note only the person who clicked can see.
fn private(text: impl Into<String>) -> CreateInteractionResponse {
    CreateInteractionResponse::Message(
        CreateInteractionResponseMessage::new().content(text).ephemeral(true),
    )
}

/// Swaps the clicked message for plain text.
fn replaced(text: impl Into<String>) -> CreateInteractionResponse {
    CreateInteractionResponse::UpdateMessage(
        CreateInteractionResponseMessage::new()
            .content(text)
            .components(vec![])
            .allowed_mentions(CreateAllowedMentions::new()),
    )
}

fn log<T>(result: serenity::Result<T>) {
    if let Err(e) = result {
        eprintln!("Discord error: {e}");
    }
}

pub fn commands() -> Vec<CreateCommand> {
    let level = Level::ALL.into_iter().fold(
        CreateCommandOption::new(CommandOptionType::String, "level", "How strong ZChess plays (default: medium)"),
        |o, l| o.add_string_choice(l.label(), l.name()),
    );
    vec![
        CreateCommand::new("play")
            .description("Start a game of chess")
            .dm_permission(false)
            .add_option(CreateCommandOption::new(
                CommandOptionType::User,
                "friend",
                "Who to play (leave empty to play ZChess)",
            ))
            .add_option(level),
        CreateCommand::new("move")
            .description("Type a move instead of using the menus")
            .dm_permission(false)
            .add_option(
                CreateCommandOption::new(CommandOptionType::String, "move", "For example e4, Nf3 or e2e4")
                    .required(true)
                    .max_length(12),
            ),
        CreateCommand::new("board").description("Show your game again").dm_permission(false),
        CreateCommand::new("help").description("How to play").dm_permission(false),
    ]
}

/// The connection's event handler.
pub struct Handler(pub Arc<Bot>);

#[async_trait]
impl EventHandler for Handler {
    async fn ready(&self, ctx: Context, ready: Ready) {
        println!("Connected as {}", ready.user.name);
        ctx.set_activity(Some(ActivityData::playing("chess · /play")));
        if self.0.started.swap(true, Ordering::Relaxed) {
            return; // Only a reconnection.
        }
        match Command::set_global_commands(&ctx.http, commands()).await {
            Ok(c) => println!("{} commands ready", c.len()),
            Err(e) => eprintln!("could not register commands: {e}"),
        }
        match self.0.channel.to_channel(&ctx).await {
            Ok(_) => println!("Playing in channel {}", self.0.channel),
            Err(e) => eprintln!("cannot see channel {}: {e}. Check channel_id and the bot's access.", self.0.channel),
        }
        // Finish any reply that a restart cut short.
        let waiting: Vec<Game> = self.0.store().all().iter()
            .filter(|g| matches!(g.to_move(), Player::Engine(_)))
            .cloned()
            .collect();
        for game in waiting {
            let (bot, ctx) = (self.0.clone(), ctx.clone());
            tokio::spawn(async move {
                if let Some(shown) = bot.engine_turn(&game).await {
                    bot.redraw(&ctx, &shown).await;
                }
            });
        }
    }

    async fn interaction_create(&self, ctx: Context, interaction: Interaction) {
        match interaction {
            Interaction::Command(c) => log(self.0.command(&ctx, &c).await),
            Interaction::Component(c) => log(self.0.component(&ctx, &c).await),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bot(name: &str) -> (Arc<Bot>, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!("zchess-{name}-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        (Arc::new(Bot::new(1, Store::open(&path).unwrap())), path)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn forty_people_play_at_once() {
        let (bot, path) = bot("many");
        let mut people = Vec::new();
        for user in 1..=40u64 {
            let bot = bot.clone();
            people.push(tokio::spawn(async move {
                let me = Player::Human(user);
                let mut game = bot.start(me, Player::Engine(Level::Easy)).unwrap();
                for _ in 0..12 {
                    let shown = bot
                        .play(game.id, me, Some(game.moves.len()), |t| Ok(t.pos_first()))
                        .unwrap();
                    if shown.end.is_some() {
                        return;
                    }
                    let reply = bot.engine_turn(&shown.game).await.unwrap();
                    assert_eq!(reply.game.moves.len(), shown.game.moves.len() + 1);
                    if reply.end.is_some() {
                        return;
                    }
                    game = reply.game;
                }
            }));
        }
        for p in people {
            p.await.unwrap();
        }
        let saved = Store::open(&path).unwrap();
        assert!(saved.all().iter().all(|g| g.moves.len() == 24));
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn double_clicks_count_once() {
        let (bot, path) = bot("double");
        let game = bot.start(Player::Human(1), Player::Human(2)).unwrap();
        let clicks: Vec<_> = (0..20)
            .map(|_| {
                let (bot, id) = (bot.clone(), game.id);
                tokio::spawn(async move { bot.play(id, Player::Human(1), Some(0), |t| t.parse("e4")).is_ok() })
            })
            .collect();
        let mut wins = 0;
        for c in clicks {
            wins += c.await.unwrap() as i32;
        }
        assert_eq!(wins, 1);
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn people_cannot_interfere_or_join_twice() {
        let (bot, path) = bot("rules");
        let g = bot.start(Player::Human(1), Player::Human(2)).unwrap();
        assert!(bot.start(Player::Human(3), Player::Human(2)).is_err());
        let e4 = |t: &Table| t.parse("e4");
        assert!(bot.play(g.id, Player::Human(3), None, e4).unwrap_err().contains("isn't your game"));
        assert!(bot.play(g.id, Player::Human(2), None, e4).unwrap_err().contains("not your turn"));
        assert!(bot.play(g.id, Player::Human(1), Some(5), e4).unwrap_err().contains("out of date"));
        assert!(bot.play(g.id, Player::Human(1), None, |t| t.parse("e9")).unwrap_err().contains("isn't possible"));
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn resigning_while_zchess_thinks_is_safe() {
        let (bot, path) = bot("resign");
        let g = bot.start(Player::Human(1), Player::Engine(Level::Hard)).unwrap();
        let s = bot.play(g.id, Player::Human(1), None, |t| t.parse("e4")).unwrap();
        let (reply, ended) = tokio::join!(bot.engine_turn(&s.game), async {
            bot.finish(g.id, |g| g.resign(1))
        });
        assert!(ended.is_some() && reply.is_none());
        assert!(bot.start(Player::Human(1), Player::Engine(Level::Easy)).is_ok());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn commands_have_valid_shapes() {
        let json = serde_json::to_value(commands()).unwrap();
        for c in json.as_array().unwrap() {
            assert!(c["description"].as_str().unwrap().len() <= 100);
        }
        assert_eq!(json.as_array().unwrap().len(), 4);
        let level = &json[0]["options"][1]["choices"][1];
        assert_eq!(level["name"], "Medium (~1370 Elo)");
        assert_eq!(level["value"], "medium");
    }
}
