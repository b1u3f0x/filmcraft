//! The AI state kept on a [`Session`]: the tool view, the consent ledger and UI requests.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use craft_ai_client::{AiClient, AppTools, ProviderFactory};
use craft_ai_core::{AppId, ConsentLedger};
use filmcraft_engine::Session;

use crate::budget::{Budget, budget_path};
use crate::generate::{JobRecord, PendingJob};
use crate::tools::{APP, ensure_own_tools};
use crate::write::PendingWrite;

/// FilmCraft's AI state, one per [`Session`]; get it with [`state`].
pub struct AiState {
    /// The shared tool choices seen as FilmCraft, or the reason the AI client could not be built
    /// (then every tool reports that reason and FilmCraft runs without AI).
    pub tools: Result<AppTools, String>,
    /// The person's saved agreements for FilmCraft (empty when none or unreadable).
    pub ledger: ConsentLedger,
    /// Set by `ai.openGenerate` for the UI: opens Generate… with what it names filled in. The UI
    /// takes it.
    pub open_generate: Option<OpenGenerate>,
    /// The agent budget as this process last read or saved it, for display. The file
    /// (`ai-budget.json` in the data folder) is the truth: every change reads it fresh under its
    /// lock ([`Budget::update`]).
    pub budget: Budget,
    /// Generate jobs still running or not yet imported (see `generate::poll`).
    pub pending: Vec<PendingJob>,
    /// Finished generate jobs, newest last, for `ai.jobs`.
    pub records: Vec<JobRecord>,
    /// Settled generate jobs' results not yet taken by [`crate::generate::finished`], oldest first.
    pub outcomes: Vec<(u64, Result<Vec<(PathBuf, Option<u64>)>, String>)>,
    /// Write jobs whose text has not been taken yet (see `write::take`).
    pub writes: Vec<PendingWrite>,
}

impl AiState {
    /// Builds the client from the standard AI folder (`CRAFT_AI_DIR` overrides it) and makes sure
    /// FilmCraft's own tool is declared. Never fails: a missing client is kept as its reason.
    fn load() -> Self {
        let client = AppId::new(APP).map_err(|e| e.to_string()).and_then(|app| AiClient::standard(app).map_err(|e| e.message));
        let (tools, ledger) = match client {
            Ok(client) => {
                let ledger = client.consent_file().map(|f| f.load_or_empty()).unwrap_or_default();
                let tools = AppTools::with_client(client.with_factory(current_factory()));
                if let Err(why) = ensure_own_tools(&tools) {
                    log::warn!("AI: could not declare FilmCraft's own tools: {why}");
                }
                (Ok(tools), ledger)
            }
            Err(why) => {
                log::warn!("AI: no AI client, AI tools are off: {why}");
                (Err(why), ConsentLedger::default())
            }
        };
        Self {
            tools,
            ledger,
            open_generate: None,
            budget: Budget::load(&budget_path()),
            pending: Vec::new(),
            records: Vec::new(),
            outcomes: Vec::new(),
            writes: Vec::new(),
        }
    }
}

/// What `ai.openGenerate` asks the window to open Generate… with. Nothing here is sent anywhere:
/// the person still presses Make.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenGenerate {
    /// The bin results go to (`None`: the AI Generated bin).
    pub bin: Option<u64>,
    /// A generated item whose sidecar fills the dialog in (Regenerate, Make Variations); its
    /// results go to that item's bin.
    pub item: Option<u64>,
    /// How many takes Make starts, 1 to 4.
    pub variations: u32,
    /// A start picture (Animate…): the dialog opens on a clip from it.
    pub start: Option<PathBuf>,
}

impl Default for OpenGenerate {
    fn default() -> Self {
        Self { bin: None, item: None, variations: 1, start: None }
    }
}

/// The session's AI state, built on first use.
pub fn state(s: &mut Session) -> &mut AiState {
    s.extensions.get_or_insert_with(AiState::load)
}

/// FilmCraft's provider factory: the standard adapters, with FilmCraft's own Seedance adapter in
/// place of the built-in one (same name, so saved connections keep working).
pub fn factory() -> ProviderFactory {
    let mut f = ProviderFactory::standard();
    f.register(crate::seedance::NAME, crate::seedance::build);
    f
}

type MakeFactory = Box<dyn Fn() -> ProviderFactory + Send + Sync>;

/// A factory a test put in place of [`factory`].
static TEST_FACTORY: Mutex<Option<MakeFactory>> = Mutex::new(None);

/// Uses `f` instead of [`factory`] for every AI state built after this call, so tests can supply
/// a fake provider. Call it before the first [`state`] of the session under test.
#[doc(hidden)]
pub fn set_factory_for_tests(f: impl Fn() -> ProviderFactory + Send + Sync + 'static) {
    *TEST_FACTORY.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(f));
}

/// The factory for a new client: a test's, else [`factory`].
pub(crate) fn current_factory() -> ProviderFactory {
    match TEST_FACTORY.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
        Some(make) => make(),
        None => factory(),
    }
}
