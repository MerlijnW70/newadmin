use clients::{
    AddContact, AddressInput, Client, ClientInput, Contact, ContactInput, CreateClient,
    UpdateClient,
};
use commands::{Command, execute};
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R, TenantId, UserId};

pub struct World {
    pub test_db: TestDb,
    pub org: TenantId,
    pub other: TenantId,
    pub user: UserId,
}

impl World {
    pub async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let mut orgs = Vec::new();
        for slug in ["alpha", "beta"] {
            let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
            let id = sqlx::query_scalar(sql).bind(slug).fetch_one(pool).await;
            orgs.push(TenantId::from_uuid(id.unwrap()));
        }
        let sql = "INSERT INTO users (email, display_name) \
                   VALUES ('owner@example.com', 'Owner') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        World {
            org: orgs[0],
            other: orgs[1],
            user: UserId::from_uuid(user),
            test_db,
        }
    }

    pub fn db(&self) -> &Db {
        self.test_db.db()
    }

    pub async fn run_in<C: Command>(&self, org: TenantId, role: R, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, org, role, cmd).await
    }

    pub async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        self.run_in(self.org, R::Owner, cmd).await
    }

    pub async fn client(&self, name: &str, email: Option<&str>) -> Client {
        let input = ClientInput {
            email: email.map(String::from),
            ..client_input(name)
        };
        self.run(CreateClient { input }).await.unwrap()
    }

    pub async fn set_email(&self, client: &Client, email: &str) -> Client {
        let input = ClientInput {
            email: Some(email.into()),
            ..client_input(&client.name)
        };
        let update = UpdateClient {
            id: client.id,
            expected_version: client.version,
            input,
        };
        self.run(update).await.unwrap()
    }

    pub async fn add(&self, client: &Client, input: ContactInput) -> Contact {
        let client_id = client.id;
        self.run(AddContact { client_id, input }).await.unwrap()
    }

    pub async fn primaries(&self, client: &Client) -> Vec<String> {
        let sql = "SELECT name FROM client_contacts WHERE client_id = $1 AND is_primary";
        let query = sqlx::query_scalar(sql).bind(client.id);
        query.fetch_all(self.db().pool()).await.unwrap()
    }

    pub async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

pub fn client_input(name: &str) -> ClientInput {
    ClientInput {
        kind: "company".into(),
        name: name.into(),
        email: None,
        phone: None,
        vat_number: None,
        coc_number: None,
        address: AddressInput::default(),
        payment_term_days: None,
        notes: None,
        document_locale: None,
    }
}

pub fn person(name: &str, email: Option<&str>) -> ContactInput {
    ContactInput {
        name: name.into(),
        email: email.map(String::from),
        ..ContactInput::default()
    }
}

pub fn code<T: std::fmt::Debug>(result: AppResult<T>) -> &'static str {
    result.unwrap_err().code().as_str()
}
