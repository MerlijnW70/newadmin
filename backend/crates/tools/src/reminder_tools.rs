use std::future::Future;

use commands::Batch;
use db::Db;
use kernel::{AppResult, Permission, TenantId};
use reminders::send::obsolete;
use reminders::{
    ReminderQuery, ReminderView, SendReminder, Sending, list_reminders, send_in, send_reminder,
};
use serde_json::Value;

use crate::dispatch::{Call, output, parse};
use crate::read::ReadQuery;
use crate::registry::{Effect, Tool};

pub struct RemindersList;
pub struct RemindersSend;

impl ReadQuery for RemindersList {
    const NAME: &'static str = "reminders.list";
    const PERMISSION: Permission = Permission::DocumentsRead;
    type Input = ReminderQuery;
    type Output = Vec<ReminderView>;

    fn query(
        db: &Db,
        tenant: TenantId,
        input: ReminderQuery,
    ) -> impl Future<Output = AppResult<Vec<ReminderView>>> + Send {
        list_reminders(db, tenant, input)
    }
}

impl Tool for RemindersSend {
    const NAME: &'static str = reminders::send::SEND;
    const PERMISSION: Permission = Permission::InvoicesIssue;
    const EFFECT: Effect = Effect::Write;
    type Input = SendReminder;

    async fn call(call: Call<'_>, input: Value) -> AppResult<Value> {
        let input = parse::<SendReminder>(input)?;
        let who = (call.actor, call.tenant, call.role);
        let sent = send_reminder(call.db, who, call.trail.clone(), input, false).await?;
        output(&sent)
    }

    async fn call_in(batch: &mut Batch<'_>, input: Value) -> AppResult<Value> {
        let input = parse::<SendReminder>(input)?;
        match send_in(batch, input, false).await? {
            Sending::Sent(sent) => output(&sent),
            Sending::Obsolete => Err(obsolete()),
        }
    }
}
