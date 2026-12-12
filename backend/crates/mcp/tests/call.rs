#![cfg(test)]

use agents::{AgentPrincipal, CreateGrant, resolve};
use commands::execute;
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, MembershipRole as R, TenantId, UserId};
use mcp::Session;
use mcp::call::{UNKNOWN_TOOL, call, proposal_output};
use mcp::jsonrpc::RpcError;
use mcp::tools::{entry, list};
use proposals::{ToolAutonomyInput, UpdateAutonomy, get_proposal};
use serde_json::{Value, json};
use sqlx::types::Uuid;
use tools::{Effect, dispatch, registry};

const NAME: &str = "Ledger Lane";

struct World {
    test_db: TestDb,
    org: TenantId,
    owner: UserId,
}

type AuditRow = (String, String, Option<Uuid>, Option<Uuid>, Option<Uuid>);

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Fictional', 'fictional') \
                   RETURNING id";
        let org = sqlx::query_scalar(sql).fetch_one(test_db.db().pool()).await;
        let mut world = World {
            org: TenantId::from_uuid(org.unwrap()),
            owner: UserId::from_uuid(Uuid::nil()),
            test_db,
        };
        world.owner = world.member("owner@example.com", R::Owner).await;
        world
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    fn human(&self) -> Actor {
        Actor {
            user_id: self.owner,
            kind: ActorKind::Human,
        }
    }

    async fn member(&self, email: &str, role: R) -> UserId {
        let sql = "INSERT INTO users (email, display_name) VALUES ($1, $1) RETURNING id";
        let id = sqlx::query_scalar(sql)
            .bind(email)
            .fetch_one(self.db().pool());
        let user = UserId::from_uuid(id.await.unwrap());
        let sql = "INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, $3)";
        sqlx::query(sql)
            .bind(self.org.as_uuid())
            .bind(user.as_uuid())
            .bind(role.as_str())
            .execute(self.db().pool())
            .await
            .unwrap();
        user
    }

    async fn agent(&self, user: UserId, role: R, scopes: &[&str]) -> AgentPrincipal {
        self.agent_with(user, role, scopes, None).await
    }

    async fn agent_with(
        &self,
        user: UserId,
        role: R,
        scopes: &[&str],
        allowlist: Option<&[&str]>,
    ) -> AgentPrincipal {
        let actor = Actor {
            user_id: user,
            kind: ActorKind::Human,
        };
        let input = CreateGrant {
            name: "Fictional agent".into(),
            scopes: scopes.iter().map(|scope| scope.to_string()).collect(),
            tool_allowlist: allowlist.map(|names| names.iter().map(|n| n.to_string()).collect()),
            expires_in_days: 30,
        };
        let created = execute(self.db(), actor, self.org, role, input)
            .await
            .unwrap();
        resolve(self.db(), &created.token).await.unwrap()
    }

    async fn owner_agent(&self) -> AgentPrincipal {
        self.agent(self.owner, R::Owner, &["tools:read", "tools:propose"])
            .await
    }

    async fn call(&self, agent: &AgentPrincipal, params: Value) -> Result<Value, RpcError> {
        let session = Session {
            db: self.db(),
            principal: agent,
            server_name: NAME,
        };
        call(&session, Some(&params)).await
    }

    async fn tool(&self, agent: &AgentPrincipal, name: &str, arguments: Value) -> Value {
        let params = json!({ "name": name, "arguments": arguments });
        self.call(agent, params).await.unwrap()
    }

    async fn create_client(&self, name: &str) -> Value {
        let input = json!({ "input": { "kind": "company", "name": name } });
        let actor = self.human();
        let created = dispatch(
            self.db(),
            actor,
            self.org,
            R::Owner,
            "clients.create",
            input,
        );
        created.await.unwrap()
    }

    async fn autonomous(&self, tool: &str) {
        let update = UpdateAutonomy {
            expected_version: 0,
            deadline_days: 3,
            tools: vec![ToolAutonomyInput {
                tool: tool.into(),
                level: "autonomous".into(),
                max_amount: None,
            }],
        };
        execute(self.db(), self.human(), self.org, R::Owner, update)
            .await
            .unwrap();
    }

    async fn audit(&self) -> Vec<AuditRow> {
        let sql = "SELECT command, actor_kind, actor_user_id, agent_grant_id, proposal_id \
                   FROM audit_log WHERE command <> 'ai.update_autonomy' \
                   AND actor_kind <> 'human' ORDER BY id";
        sqlx::query_as(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap()
    }

    async fn count(&self, table: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        sqlx::query_scalar(&sql)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn text_of(result: &Value) -> Value {
    let content = result["content"].as_array().unwrap();
    assert_eq!(content.len(), 1);
    assert_eq!(content[0]["type"], "text");
    serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap()
}

fn keys(value: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort();
    keys
}

#[tokio::test]
async fn r4_read_tools_return_compact_text_and_the_structured_object() {
    let w = World::new().await;
    let created = w.create_client("Fictional Bakery BV").await;
    let agent = w.agent(w.owner, R::Owner, &["tools:read"]).await;
    let found = w
        .tool(&agent, "clients.get", json!({ "id": created["id"] }))
        .await;
    assert_eq!(found["isError"], false);
    assert_eq!(found["structuredContent"], created);
    assert_eq!(found["content"][0]["text"], created.to_string());
    assert_eq!(keys(&found), ["content", "isError", "structuredContent"]);
    let listed = w
        .call(&agent, json!({ "name": "clients.list" }))
        .await
        .unwrap();
    let expected = dispatch(
        w.db(),
        w.human(),
        w.org,
        R::Owner,
        "clients.list",
        json!({}),
    );
    let expected = expected.await.unwrap();
    assert_eq!(listed["structuredContent"], expected);
    assert_eq!(text_of(&listed), expected);
    assert_eq!(
        listed["structuredContent"]["clients"][0]["name"],
        "Fictional Bakery BV"
    );
    assert_eq!(w.audit().await, Vec::new());
    w.drop().await;
}

#[tokio::test]
async fn r4_e3_a_write_under_review_becomes_a_pending_proposal() {
    let w = World::new().await;
    let agent = w.owner_agent().await;
    let arguments = json!({ "input": { "kind": "company", "name": "Fictional Mill BV" } });
    let result = w.tool(&agent, "clients.create", arguments.clone()).await;
    assert_eq!(result["isError"], false);
    let output = &result["structuredContent"];
    assert_eq!(keys(output), ["approval", "proposal_id", "status"]);
    assert_eq!(output["status"], "pending");
    assert_eq!(output["approval"], "pending_review");
    assert_eq!(&text_of(&result), output);
    let id: Uuid = serde_json::from_value(output["proposal_id"].clone()).unwrap();
    let proposal = get_proposal(w.db(), w.org, id).await.unwrap();
    assert_eq!(proposal.summary, "clients.create via Fictional agent");
    assert_eq!(proposal.origin, "mcp");
    assert_eq!(
        (proposal.model, proposal.rationale, proposal.usage_id),
        (None, None, None)
    );
    assert_eq!(proposal.created_by, w.owner);
    assert_eq!(proposal.steps.len(), 1);
    assert_eq!(proposal.steps[0].tool, "clients.create");
    assert_eq!(proposal.steps[0].input, arguments);
    assert_eq!(proposal.decided_by, None);
    assert_eq!(w.count("clients").await, 0);
    let expected = vec![(
        "ai.create_proposal".to_string(),
        "agent".to_string(),
        Some(w.owner.as_uuid()),
        Some(agent.grant_id),
        None,
    )];
    assert_eq!(w.audit().await, expected);
    w.drop().await;
}

#[tokio::test]
async fn r4_a_write_under_an_autonomous_policy_is_applied_by_the_policy() {
    let w = World::new().await;
    w.autonomous("clients.create").await;
    let agent = w.owner_agent().await;
    let arguments = json!({ "input": { "kind": "company", "name": "Fictional Mill BV" } });
    let result = w.tool(&agent, "clients.create", arguments).await;
    let output = &result["structuredContent"];
    assert_eq!(
        keys(output),
        ["approval", "outputs", "proposal_id", "status"]
    );
    assert_eq!(output["status"], "applied");
    assert_eq!(output["approval"], "auto_approved");
    let outputs = output["outputs"].as_array().unwrap();
    assert_eq!(outputs.len(), 1);
    assert_eq!(outputs[0]["name"], "Fictional Mill BV");
    assert_eq!(&text_of(&result), output);
    let id: Uuid = serde_json::from_value(output["proposal_id"].clone()).unwrap();
    let proposal = get_proposal(w.db(), w.org, id).await.unwrap();
    assert_eq!(proposal.decided_by, None);
    assert_eq!(proposal.steps[0].output.as_ref(), Some(&outputs[0]));
    assert_eq!(w.count("clients").await, 1);
    let owner = Some(w.owner.as_uuid());
    let expected = vec![
        (
            "ai.create_proposal".into(),
            "agent".into(),
            owner,
            Some(agent.grant_id),
            None,
        ),
        ("clients.create".into(), "ai".into(), owner, None, Some(id)),
        (
            "ai.apply_proposal".into(),
            "ai".into(),
            owner,
            None,
            Some(id),
        ),
    ];
    assert_eq!(w.audit().await, expected);
    w.drop().await;
}

#[tokio::test]
async fn r4_a_failed_autonomous_apply_reports_the_status_without_outputs() {
    let w = World::new().await;
    w.autonomous("clients.create").await;
    let agent = w.owner_agent().await;
    let arguments = json!({ "input": { "kind": "company" } });
    let result = w.tool(&agent, "clients.create", arguments).await;
    assert_eq!(result["isError"], false);
    let output = &result["structuredContent"];
    assert_eq!(keys(output), ["approval", "proposal_id", "status"]);
    assert_eq!(output["status"], "failed");
    assert_eq!(w.count("clients").await, 0);
    w.drop().await;
}

#[tokio::test]
async fn r4_domain_errors_are_tool_results_with_is_error() {
    let w = World::new().await;
    let agent = w.owner_agent().await;
    let reference = json!({ "$step": 0, "$pointer": "/id" });
    let arguments = json!({ "input": { "kind": "company", "name": reference } });
    let invalid = w.tool(&agent, "clients.create", arguments).await;
    assert_eq!(keys(&invalid), ["content", "isError"]);
    assert_eq!(invalid["isError"], true);
    let body = text_of(&invalid);
    assert_eq!(body["code"], "validation_failed");
    assert_eq!(body["message"], "Validation failed");
    let fields = json!([{
        "field": "steps[0].input",
        "code": "invalid_step_reference",
        "message": "Step reference must point to an earlier step",
    }]);
    assert_eq!(body["fields"], fields);
    assert_eq!(w.count("ai_proposals").await, 0);
    let owner = Some(w.owner.as_uuid());
    let failed = (
        "ai.create_proposal".into(),
        "agent".into(),
        owner,
        Some(agent.grant_id),
        None,
    );
    assert_eq!(w.audit().await, vec![failed]);
    let missing = w
        .tool(&agent, "clients.get", json!({ "id": Uuid::nil() }))
        .await;
    assert_eq!(missing["isError"], true);
    assert_eq!(
        text_of(&missing),
        json!({ "code": "not_found", "message": "Resource not found" })
    );
    let bad = w.tool(&agent, "clients.get", json!({ "id": "nope" })).await;
    let body = text_of(&bad);
    assert_eq!(keys(&body), ["code", "message"]);
    assert_eq!(body["code"], "invalid_tool_input");
    assert!(body["message"].as_str().unwrap().contains("UUID"), "{body}");
    w.drop().await;
}

#[tokio::test]
async fn r4_e1_e2_unknown_and_disallowed_tools_give_the_same_error() {
    let w = World::new().await;
    let reader = w.agent(w.owner, R::Owner, &["tools:read"]).await;
    let viewer = w.member("viewer@example.com", R::ReadOnly).await;
    let readonly = w
        .agent(viewer, R::ReadOnly, &["tools:read", "tools:propose"])
        .await;
    let listed = w
        .agent_with(w.owner, R::Owner, &["tools:read"], Some(&["clients.get"]))
        .await;
    let args = json!({ "input": { "kind": "company", "name": "Fictional Mill BV" } });
    let cases = [
        (&reader, "clients.create"),
        (&readonly, "clients.create"),
        (&readonly, "bank.list_transactions"),
        (&listed, "clients.list"),
        (&reader, "clients.drop"),
        (&reader, ""),
    ];
    for (agent, name) in cases {
        let params = json!({ "name": name, "arguments": args });
        assert_eq!(w.call(agent, params).await, Err(UNKNOWN_TOOL), "{name}");
    }
    assert_eq!(
        UNKNOWN_TOOL.to_json(),
        json!({ "code": -32602, "message": "unknown tool" })
    );
    assert_eq!(w.count("ai_proposals").await, 0);
    assert_eq!(w.audit().await, Vec::new());
    let allowed = w
        .tool(&listed, "clients.get", json!({ "id": Uuid::nil() }))
        .await;
    assert_eq!(allowed["isError"], true);
    w.drop().await;
}

#[tokio::test]
async fn r4_malformed_call_params_are_invalid_params() {
    let w = World::new().await;
    let agent = w.owner_agent().await;
    let cases = [
        json!([]),
        json!({}),
        json!({ "name": 5 }),
        json!({ "name": "clients.list", "arguments": [] }),
        json!({ "name": "clients.list", "arguments": "{}" }),
        json!({ "name": "clients.list", "arguments": null }),
    ];
    for params in cases {
        assert_eq!(
            w.call(&agent, params.clone()).await,
            Err(RpcError::INVALID_PARAMS),
            "{params}"
        );
    }
    let session = Session {
        db: w.db(),
        principal: &agent,
        server_name: NAME,
    };
    assert_eq!(call(&session, None).await, Err(RpcError::INVALID_PARAMS));
    w.drop().await;
}

#[tokio::test]
async fn r3_e1_e2_the_list_holds_the_allowed_tools_in_registry_order() {
    let w = World::new().await;
    let owner = w.owner_agent().await;
    let listed = list(&owner);
    assert_eq!(keys(&listed), ["tools"]);
    let tools = listed["tools"].as_array().unwrap();
    let all: Vec<Value> = registry().iter().map(entry).collect();
    assert_eq!(tools, &all);
    assert_eq!(tools.len(), registry().len());
    let reader = w.agent(w.owner, R::Owner, &["tools:read"]).await;
    let viewer = w.member("viewer@example.com", R::ReadOnly).await;
    let readonly = w
        .agent(viewer, R::ReadOnly, &["tools:read", "tools:propose"])
        .await;
    let names = |agent: &AgentPrincipal| -> Vec<String> {
        let tools = list(agent)["tools"].as_array().unwrap().clone();
        tools
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect()
    };
    let reads: Vec<String> = registry()
        .iter()
        .filter(|spec| spec.effect == Effect::Read)
        .map(|spec| spec.name.to_string())
        .collect();
    assert_eq!(names(&reader), reads);
    let readonly_reads = [
        "clients.list",
        "clients.get",
        "documents.list",
        "documents.get",
        "payments.list",
        "receivables.list",
        "peppol.transmissions",
        "inbox.list",
        "inbox.get",
        "mail.messages",
        "reminders.list",
        "documents.price_history",
    ];
    assert_eq!(names(&readonly), readonly_reads);
    let writer = w
        .agent_with(
            w.owner,
            R::Owner,
            &["tools:propose"],
            Some(&["clients.create"]),
        )
        .await;
    assert_eq!(names(&writer), ["clients.create"]);
    w.drop().await;
}

#[tokio::test]
async fn r4_proposal_outputs_list_step_outputs_only_when_applied() {
    let w = World::new().await;
    w.autonomous("clients.create").await;
    let agent = w.owner_agent().await;
    let arguments = json!({ "input": { "kind": "company", "name": "Fictional Mill BV" } });
    let result = w.tool(&agent, "clients.create", arguments).await;
    let id = serde_json::from_value::<Uuid>(result["structuredContent"]["proposal_id"].clone());
    let mut proposal = get_proposal(w.db(), w.org, id.unwrap()).await.unwrap();
    let applied = proposal_output(&proposal);
    assert_eq!(applied["outputs"].as_array().unwrap().len(), 1);
    proposal.status = "rejected".into();
    assert_eq!(proposal_output(&proposal).get("outputs"), None);
    w.drop().await;
}
