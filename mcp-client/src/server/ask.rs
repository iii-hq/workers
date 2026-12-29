//! Tool calls that wait for a person: the call that opens a form, and the
//! one repeat that carries its answer.
use std::collections::BTreeMap;

use rmcp::model::{CallToolRequestParams, CallToolResponse, InputRequiredResult, InputResponses};
use tokio::time::{Instant, timeout_at};

use super::{
    Arc, AtomicU64, BlockCtx, CallFailure, Conn, ErrorCode, Manager, Ordering, SESSION_UNREADABLE,
    Server, ServiceError, Stage, State, Value, failure_text, function_id, now_ms, read_id, scrub,
    speaks_forms, tool_result, wire,
};
use crate::answer_first::Answered;
use crate::forms::{
    Account, AnswerRequest, AnswerResponse, Answering, DROPPED, FormAction, FormOutcome, FormsList,
    GONE, MAX_ROUNDS, Question, lost, parts_of,
};

/// An older server knows no answers to forms: it would read one, a refusal
/// too, as the bare call, and could run it.
const NO_FORMS: &str = "the server is connected without forms now, so the answer was not sent";

/// What one sent answer led to.
enum Step {
    Ended(AnswerResponse),
    /// The server asked on, and a function gave this answer to that form.
    GoOn(Arc<Conn>, InputResponses),
}

/// Never the same twice, so no form outlives a server entry that is removed
/// and added again.
pub(super) fn next_identity() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl Server {
    /// The entry or a credential it names changed, or it was signed out: what
    /// was asked before is not answered as whoever comes now.
    pub(super) fn new_identity(&self) {
        let now = next_identity();
        self.identity.store(now, Ordering::SeqCst);
        self.forms.drop_of(&self.name, |a| a.identity != now);
    }

    /// Whether a call made as `account` can still be answered as them. With
    /// no live session the next one decides.
    fn still(&self, account: &Account) -> bool {
        let live = self.peer.read().unwrap().as_ref().map(|c| c.account());
        account.identity == self.identity.load(Ordering::SeqCst)
            && live.is_none_or(|live| live == *account)
    }

    /// Takes the session `conn` for the calls to come, and drops what was
    /// asked as someone else.
    pub(super) fn go_live(&self, conn: Arc<Conn>) {
        *self.peer.write().unwrap() = Some(conn);
        self.forms.drop_of(&self.name, |a| !self.still(a));
    }

    /// The vault holds another sign-in than `conn` was made with, or none:
    /// `conn` can send nothing any more, and the server connects again.
    pub(super) fn session_changed(&self, conn: &Arc<Conn>) {
        let gone = conn.account();
        self.forms.drop_of(&self.name, |a| *a == gone);
        let live = self.peer.read().unwrap().clone();
        if live.is_some_and(|live| Arc::ptr_eq(&live, conn)) {
            let message = failure_text(&self.name, &CallFailure::SessionChanged);
            let (state, code) = (State::Unavailable, ErrorCode::ConnectFailed);
            self.leave_ready(state, Stage::Connect, code, message);
        }
    }

    /// `question` with the form `asked` holds, or why no one can be asked.
    fn question_of(
        &self,
        asked: InputRequiredResult,
        mut question: Question,
    ) -> Result<Question, String> {
        if question.round > MAX_ROUNDS {
            return Err(format!(
                "`{}` asked for more than {MAX_ROUNDS} forms for one call",
                self.name
            ));
        }
        question.parts = parts_of(&asked, |text| scrub(text, &self.secrets.values()))?;
        question.request_state = asked.request_state;
        Ok(question)
    }

    /// What a function named in `answer_first` answers to `question`, and the
    /// session that can carry it. `None`: the person is asked.
    async fn answered_first(&self, question: &Question) -> Option<(Answered, Option<Arc<Conn>>)> {
        // The forms of a managed account are its manager's alone.
        if self.storage_key != self.name {
            return None;
        }
        let answered = self.forms.answered_first(question).await?;
        // Looked up now: the session may have changed while it was asked.
        let live = self.peer.read().unwrap().clone();
        let account = &question.account;
        let conn = live.filter(|conn| {
            self.ready_on(conn)
                && speaks_forms(&conn.peer)
                && conn.account() == *account
                && self.still(account)
        });
        // A refusal stands even when the server cannot hear it.
        if conn.is_none() && answered.action == FormAction::Accept {
            return None;
        }
        Some((answered, conn))
    }

    /// Opens the form of `question`, in the place of the one just `answered`
    /// when there was one.
    fn open_form(
        &self,
        question: Question,
        answered: Option<&mut Answering>,
    ) -> Result<(), String> {
        let account = question.account.clone();
        let changed = || {
            format!(
                "the entry or the sign-in of `{}` changed during the call",
                self.name
            )
        };
        if !self.still(&account) {
            return Err(changed());
        }
        match answered {
            Some(answered) => answered.advance(question)?,
            None => self.forms.ask(question)?,
        }
        // Changed since the check above: nothing else would drop this form.
        if !self.still(&account) {
            self.forms.drop_of(&self.name, |a| *a == account);
            return Err(changed());
        }
        Ok(())
    }

    /// What a call answered `input_required` returns: an error, since the tool
    /// has not run, unless a function answered the form.
    pub(super) async fn wait_for_person(
        &self,
        asked: InputRequiredResult,
        question: Question,
    ) -> Result<Value, String> {
        let tool = question.params.name.to_string();
        let nothing = |why: String| format!("nothing was done: {why}");
        let question = self.question_of(asked, question).map_err(nothing)?;
        if let Some((answered, conn)) = self.answered_first(&question).await {
            // The same call may have been put to a person meanwhile: theirs to
            // accept then, and this one joins it.
            let (params, account) = (&question.params, &question.account);
            let waits = self.forms.waits(&self.name, params, account, None);
            if answered.action != FormAction::Accept || waits.is_none() {
                return self.without_person(question, answered, conn).await;
            }
        }
        self.open_form(question, None).map_err(nothing)?;
        Err(self.waiting(&tool))
    }

    /// Ends a call with what a function `answered` to its form. No form opens,
    /// and whoever made the call gets the outcome as that of any call.
    async fn without_person(
        &self,
        question: Question,
        answered: Answered,
        conn: Option<Arc<Conn>>,
    ) -> Result<Value, String> {
        let tool = question.params.name.to_string();
        let mut answering = self.forms.unopened(question, &answered)?;
        let ended = match conn {
            Some(conn) => self.carry(conn, &mut answering, answered.responses).await?,
            None => self.told(&answering, AnswerResponse::failed(self.unheard())),
        };
        answering.outcome = Some(ended.outcome);
        match ended.outcome {
            FormOutcome::Done => Ok(ended.result.unwrap_or_default()),
            FormOutcome::AskedAgain => Err(self.waiting(&tool)),
            _ => Err(ended.message.unwrap_or_default()),
        }
    }

    fn unheard(&self) -> String {
        format!("`{}` could not be told", self.name)
    }

    /// `ended`, which says so when it was a function that declined.
    fn told(&self, answering: &Answering, mut ended: AnswerResponse) -> AnswerResponse {
        if ended.outcome != FormOutcome::Done
            && let Some(refusal) = answering.refusal()
        {
            let said = ended.message.take().unwrap_or_default();
            let text = format!("{refusal}. What came of it: {said}");
            ended.message = Some(scrub(&text, &self.secrets.values()));
        }
        ended
    }

    /// Puts the next form of `answering`'s call to the functions, then to the
    /// person. The answer to go on with when a function gave one.
    async fn ask_on(
        &self,
        asked: InputRequiredResult,
        next: Question,
        answering: &mut Answering,
    ) -> Result<Option<(Arc<Conn>, InputResponses)>, String> {
        let next = self.question_of(asked, next)?;
        let Some((answered, conn)) = self.answered_first(&next).await else {
            self.open_form(next, Some(answering))?;
            return Ok(None);
        };
        answering.go_on(next, &answered)?;
        let conn = conn.ok_or_else(|| self.unheard())?;
        Ok(Some((conn, answered.responses)))
    }

    fn waiting(&self, tool: &str) -> String {
        let id = function_id(&self.name, tool);
        let place = match self.name == self.storage_key {
            true => "on the MCP client page",
            false => "with the worker that manages this account",
        };
        format!(
            "waiting_for_person: nothing was done yet. `{}` wants a person to approve or complete this call, and its form is open {place}. Ask them to answer it there; the call then goes on by itself. Do not call `{id}` again for this",
            self.name
        )
    }

    /// The answer to a call whose form is open already: it is not sent again.
    pub(super) fn waits_already(
        &self,
        params: &CallToolRequestParams,
        conn: &Conn,
        chat: Option<&String>,
    ) -> Option<String> {
        let tool = &params.name;
        let answering = self
            .forms
            .waits(&self.name, params, &conn.account(), chat)?;
        Some(match answering {
            false => self.waiting(tool),
            true => format!(
                "waiting_for_outcome: a person answered the form of this call, and the answer is with `{}` now. How it ends is still to come. Do not call `{}` again for this",
                self.name,
                function_id(&self.name, tool)
            ),
        })
    }

    /// Sends the answered call, and again for each further form of it that a
    /// function answers.
    async fn carry(
        &self,
        mut conn: Arc<Conn>,
        answering: &mut Answering,
        mut responses: InputResponses,
    ) -> Result<AnswerResponse, String> {
        loop {
            answering.log_sending();
            let step = self.repeat(conn, answering, responses).await?;
            match step {
                Step::Ended(ended) => return Ok(self.told(answering, ended)),
                Step::GoOn(next, answer) => (conn, responses) = (next, answer),
            }
        }
    }

    /// Sends the answered call, all of it within one call's limit. It goes
    /// out again only as an ordinary call does, after a 401 and with the
    /// credential acquired anew: the server read nothing of it then. `Err`:
    /// it never read it, and the form waits for another answer.
    async fn repeat(
        &self,
        mut conn: Arc<Conn>,
        answering: &mut Answering,
        responses: InputResponses,
    ) -> Result<Step, String> {
        let action = answering.action;
        let question = answering.question.clone();
        let mut params = question.params.clone();
        params.input_responses = Some(responses);
        params.request_state.clone_from(&question.request_state);
        let secs = self.timings.call.as_secs();
        let deadline = Instant::now() + self.timings.call;
        let mut renewed = false;
        let response = loop {
            answering.out = true;
            let sent = timeout_at(deadline, conn.peer.call_tool_once(params.clone())).await;
            let failure = match sent {
                Ok(Ok(response)) => break Ok(Some(response)),
                // An answer rmcp cannot read.
                Ok(Err(ServiceError::UnexpectedResponse)) => break Ok(None),
                Ok(Err(e)) => self.classify(&e),
                Err(_) => break Err(CallFailure::Timeout { secs }),
            };
            let failure = match failure {
                CallFailure::CredentialRejected { .. } if !renewed => {
                    (renewed, answering.out) = (true, false);
                    match timeout_at(deadline, self.recover(conn.clone())).await {
                        Ok(Ok(fresh)) if fresh.account() == question.account => {
                            if speaks_forms(&fresh.peer) {
                                conn = fresh;
                                continue;
                            }
                            CallFailure::Rejected(NO_FORMS.into())
                        }
                        // Another key by now: not the account that was asked.
                        Ok(Ok(_)) => {
                            answering.settle();
                            if answering.by_function() {
                                let why = "nothing was done: the sign-in changed during the call";
                                return Ok(Step::Ended(AnswerResponse::failed(why.into())));
                            }
                            answering.tell(DROPPED);
                            return Err(GONE.into());
                        }
                        Ok(Err(failure)) => failure,
                        Err(_) => CallFailure::Rejected(SESSION_UNREADABLE.into()),
                    }
                }
                failure => self.failed_on(&conn, failure),
            };
            if !unread_by_server(&failure) {
                break Err(failure);
            }
            answering.out = false;
            let text = scrub(&failure_text(&self.name, &failure), &self.secrets.values());
            // No person's form to leave open: the call ends as any call does.
            if answering.by_function() {
                answering.settle();
                let why = format!("{text}. Nothing was done");
                return Ok(Step::Ended(AnswerResponse::failed(why)));
            }
            let stays = answering.release() && self.still(&question.account);
            let form = match failure {
                _ if !stays => "The form is gone: the entry or the sign-in changed",
                CallFailure::LoginRequired => {
                    "The form cannot be answered after a new sign-in, which drops it: the tool has to be called again then"
                }
                _ => "The form stays open",
            };
            return Err(format!("{text}. Nothing was done. {form}"));
        };
        // Asked while the answer counts as out: cut short here, its chats hear.
        let read_registered = self.registry.target(&read_id(&self.name)).await.is_some();
        // A next form takes this one's place; every other end closes it here.
        let asks_on = matches!(response, Ok(Some(CallToolResponse::InputRequired(_))))
            && action == FormAction::Accept;
        if !asks_on {
            answering.settle();
        }
        let question = answering.question.clone();
        let answer = |outcome, message: Option<String>, result| AnswerResponse {
            outcome,
            message: message.map(|m| scrub(&m, &self.secrets.values())),
            result,
        };
        let failed = |message| answer(FormOutcome::Failed, Some(message), None);
        let unknown = |message| answer(FormOutcome::Unknown, Some(message), None);
        Ok(Step::Ended(match response {
            Ok(Some(CallToolResponse::Complete(result))) => {
                let ctx = BlockCtx {
                    server: &self.name,
                    read_registered,
                    asked_uri: None,
                    many: false,
                };
                match tool_result(&wire(result), &ctx, question.keep) {
                    Ok(result) => answer(FormOutcome::Done, None, Some(result)),
                    Err(message) => failed(message),
                }
            }
            Ok(Some(CallToolResponse::InputRequired(_))) if action != FormAction::Accept => failed(
                "nothing was done: the server asked again after the form was declined".into(),
            ),
            Ok(Some(CallToolResponse::InputRequired(asked))) => {
                let next = Question {
                    round: question.round + 1,
                    asked_at: now_ms(),
                    ..question
                };
                match self.ask_on(asked, next, answering).await {
                    Ok(Some((conn, responses))) => return Ok(Step::GoOn(conn, responses)),
                    Ok(None) => answer(FormOutcome::AskedAgain, None, None),
                    Err(why) => {
                        answering.settle();
                        failed(format!("the call did not finish: {why}"))
                    }
                }
            }
            Ok(_) => unknown(self.unread()),
            Err(failure) => {
                let text = failure_text(&self.name, &failure);
                match failure {
                    CallFailure::Timeout { .. } => unknown(text),
                    // No "retry after": it may have acted before it said so.
                    CallFailure::RateLimited { .. } => unknown(format!(
                        "{} answered 429 (too many requests), and may have acted before. outcome unknown: check before calling again",
                        self.name
                    )),
                    CallFailure::Transport(_) => unknown(format!(
                        "{text}. outcome unknown: check before retrying a write"
                    )),
                    _ => failed(text),
                }
            }
        }))
    }

    /// An answer that is no tool result and no form this client can read.
    pub(super) fn unread(&self) -> String {
        format!(
            "`{}` answered with something this client cannot read, such as a form of a kind it does not support. outcome unknown: check before retrying a write",
            self.name
        )
    }
}

/// Whether the server turned the request away before reading it, or it never
/// left: the same answer can still be given.
fn unread_by_server(failure: &CallFailure) -> bool {
    match failure {
        CallFailure::CredentialRejected { .. }
        | CallFailure::LoginRequired
        | CallFailure::NoSignIn
        | CallFailure::SessionChanged
        // What a failed renewal of the session leaves behind.
        | CallFailure::Unavailable { .. } => true,
        CallFailure::Rejected(why) => why == SESSION_UNREADABLE || why == NO_FORMS,
        _ => false,
    }
}

/// What the chats a call came from hear about its end.
fn chat_text(action: FormAction, outcome: FormOutcome) -> Option<&'static str> {
    Some(match (outcome, action) {
        (FormOutcome::AskedAgain | FormOutcome::NotSent, _) => return None,
        (FormOutcome::Unknown, _) => lost(action),
        (_, FormAction::Decline | FormAction::Cancel) => {
            "was declined. Do not call it again unless the person asks"
        }
        (FormOutcome::Done, _) => {
            "was answered and the call finished. Its result went to whoever answered, and this worker keeps no copy"
        }
        // A refusal picked as one of the form's own choices ends here too.
        (FormOutcome::Failed, _) => {
            "was answered, and the server refused the call or it failed. The reason went to whoever answered, and this worker keeps no copy. Do not call it again unless the person asks"
        }
    })
}

impl Manager {
    pub fn forms(&self) -> FormsList {
        self.forms.list()
    }

    /// The open forms the caller may answer: a managed account's are its
    /// manager's alone, as its approval and its sign-in are.
    pub async fn forms_for_caller(&self) -> FormsList {
        let mut list = self.forms();
        let mut may = BTreeMap::new();
        for form in &list.forms {
            if !may.contains_key(&form.server) {
                let allowed = self.may_answer(&form.server).await.is_ok();
                may.insert(form.server.clone(), allowed);
            }
        }
        list.forms.retain(|form| may[&form.server]);
        list
    }

    /// Answers one open form. A value the form does not take, a server that
    /// is not connected and one that turns the answer away unread leave it
    /// open, and the error says so.
    pub async fn answer_form(&self, request: AnswerRequest) -> Result<AnswerResponse, String> {
        let name = self.forms.server_of(&request.id)?;
        self.may_answer(&name).await.map_err(|e| e.to_string())?;
        let server = self.servers.lock().await.get(&name).cloned();
        let ready = server.and_then(|s| {
            let conn: Arc<Conn> = s.peer.read().unwrap().clone()?;
            s.ready_on(&conn).then_some((s, conn))
        });
        let missing = match &ready {
            None => "is not connected",
            Some((_, conn)) if !speaks_forms(&conn.peer) => "is connected without forms now",
            Some(_) => "",
        };
        let ready = ready.filter(|_| missing.is_empty());
        if ready.is_none() && request.action == FormAction::Accept {
            return Err(format!(
                "`{name}` {missing}, so the answer was not sent. The form stays open"
            ));
        }
        let (mut answering, responses) = self.forms.begin(&request)?;
        let Some((server, conn)) = ready else {
            answering.settle();
            answering.outcome = Some(FormOutcome::Failed);
            let declined = chat_text(request.action, FormOutcome::Failed);
            self.forms
                .tell(&answering.question, declined.unwrap_or(DROPPED));
            return Ok(AnswerResponse {
                outcome: FormOutcome::Failed,
                message: Some(format!("Declined. `{name}` {missing} and was not told.")),
                result: None,
            });
        };
        // Never sent as another account; what changed it drops the form.
        if answering.question.account != conn.account() {
            answering.release();
            return Err(format!(
                "the entry or the sign-in of `{name}` is changing, so the answer was not sent"
            ));
        }
        let answered = server.carry(conn, &mut answering, responses).await?;
        answering.outcome = Some(answered.outcome);
        // A function may have answered a later form of the same call.
        if let Some(ended) = chat_text(answering.action, answered.outcome) {
            self.forms.tell(&answering.question, ended);
        }
        Ok(answered)
    }
}
