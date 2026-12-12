use std::net::{IpAddr, Ipv4Addr};

use ai::DraftQuoteInput;
use auth::signup::{SignupInput, SignupOutcome, signup};
use auth::{EventContext, PasswordPolicy};
use bank::{ImportStatement, TransactionsQuery, list_transactions};
use commands::execute;
use db::{Db, TestDb};
use inbox::UploadInboxDocument;
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole, TenantId, UserId};
use org::{ProfileInput, SetDefaultLocale, SetUserLocale, UpdateProfile, get_profile};
use proposals::{Proposal, list_proposals};
use serde_json::Value;
use tools::dispatch;
use uuid::Uuid;

use crate::case::{Case, QuoteInput, Refs, fill, fill_text};

pub const OWNER_EMAIL: &str = "owner@example.com";
pub const OWNER_NAME: &str = "Fictional Owner";
pub const OWNER_PASSWORD: &str = "eval-only-passphrase-2026";
pub const APP_NAME: &str = "evals";
pub const INBOX_KEY: &str = "inbox";
pub const STATEMENT_KEY: &str = "statement";
pub const TRANSACTION_PREFIX: &str = "tx";
pub const LINE_INFIX: &str = "_line";
pub const PAGE: i64 = 100;
pub const ROLE: MembershipRole = MembershipRole::Owner;

pub struct World {
    test_db: TestDb,
    pub tenant: TenantId,
    pub user: UserId,
    pub refs: Refs,
}

fn internal(error: impl std::fmt::Display) -> AppError {
    AppError::Internal(error.to_string())
}

fn id_of(output: &Value) -> AppResult<String> {
    output["id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| internal(format!("setup output has no id: {output}")))
}

pub fn line_refs(key: &str, output: &Value) -> Vec<(String, String)> {
    let lines = output["lines"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    lines
        .iter()
        .filter_map(|line| Some((line["position"].as_i64()?, line["id"].as_str()?)))
        .map(|(position, id)| (format!("{key}{LINE_INFIX}{position}"), id.to_string()))
        .collect()
}

impl World {
    pub async fn create(case: &Case) -> AppResult<World> {
        let test_db = TestDb::create().await?;
        let input = SignupInput {
            email: OWNER_EMAIL.into(),
            password: OWNER_PASSWORD.into(),
            display_name: OWNER_NAME.into(),
            organization_name: case.setup.organization.name.clone(),
        };
        let policy = PasswordPolicy::new(APP_NAME, None);
        let context = EventContext::new(IpAddr::V4(Ipv4Addr::LOCALHOST), None, false);
        let signed = signup(test_db.db(), &policy, None, input, &context).await;
        let signed = match signed {
            Ok(SignupOutcome::SignedIn(signed)) => signed,
            Ok(SignupOutcome::Pending) => {
                test_db.drop_db().await?;
                return Err(AppError::Internal("signup_pending".into()));
            }
            Err(error) => {
                test_db.drop_db().await?;
                return Err(error);
            }
        };
        let mut world = World {
            test_db,
            tenant: signed.organization_id,
            user: signed.user_id,
            refs: Refs::new(),
        };
        if let Err(error) = world.set_up(case).await {
            world.drop().await?;
            return Err(error);
        }
        Ok(world)
    }

    async fn set_up(&mut self, case: &Case) -> AppResult<()> {
        let locale = case.locale.as_str().to_string();
        let default_locale = SetDefaultLocale {
            locale: locale.clone(),
        };
        self.run(default_locale).await?;
        self.run(SetUserLocale { locale }).await?;
        if let Some(profile) = &case.setup.organization.profile {
            let profile: ProfileInput =
                serde_json::from_value(fill(profile, &self.refs)?).map_err(internal)?;
            let expected_version = get_profile(self.db(), self.tenant).await?.version;
            let update = UpdateProfile {
                expected_version,
                profile,
            };
            self.run(update).await?;
        }
        for step in &case.setup.steps {
            let input = fill(&step.input, &self.refs)?;
            let (db, actor, tenant) = (self.db(), self.actor(), self.tenant);
            let output = dispatch(db, actor, tenant, ROLE, &step.tool, input).await?;
            if let Some(key) = &step.key {
                self.refs.insert(key.clone(), id_of(&output)?);
                self.refs.extend(line_refs(key, &output));
            }
        }
        Ok(())
    }

    async fn run<C: commands::Command>(&self, command: C) -> AppResult<C::Output> {
        execute(self.db(), self.actor(), self.tenant, ROLE, command).await
    }

    pub fn db(&self) -> &Db {
        self.test_db.db()
    }

    pub fn actor(&self) -> Actor {
        Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        }
    }

    pub async fn upload(&mut self, name: &str, bytes: Vec<u8>) -> AppResult<Uuid> {
        let command = UploadInboxDocument::new(Some(name.to_string()), bytes);
        let id = self.run(command).await?.id;
        self.refs.insert(INBOX_KEY.into(), id.to_string());
        Ok(id)
    }

    pub async fn import(&mut self, bytes: &[u8]) -> AppResult<Uuid> {
        let imported = self.run(ImportStatement::from_bytes(bytes)).await?;
        let statement = imported
            .statements
            .first()
            .ok_or_else(|| internal("the statement fixture holds no statement"))?
            .id;
        self.refs
            .insert(STATEMENT_KEY.into(), statement.to_string());
        let query = TransactionsQuery {
            status: None,
            statement_id: Some(statement),
            limit: Some(PAGE),
            offset: None,
        };
        let page = list_transactions(self.db(), self.tenant, query).await?;
        for item in page.items {
            let key = format!("{TRANSACTION_PREFIX}{}", item.position);
            self.refs.insert(key, item.id.to_string());
        }
        Ok(statement)
    }

    pub fn draft_input(&self, input: &QuoteInput) -> AppResult<DraftQuoteInput> {
        let client = fill_text(&input.client, &self.refs)?;
        let client_id = Uuid::parse_str(&client)
            .map_err(|error| internal(format!("quote client {client}: {error}")))?;
        Ok(DraftQuoteInput {
            client_id,
            request: fill_text(&input.request, &self.refs)?,
        })
    }

    pub async fn proposals(&self) -> AppResult<Vec<Proposal>> {
        let found = list_proposals(self.db(), self.tenant, None, None, Some(PAGE)).await?;
        Ok(found.into_iter().rev().collect())
    }

    pub async fn drop(self) -> AppResult<()> {
        self.test_db.drop_db().await?;
        Ok(())
    }
}
