use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("uptime_states", |table| {
            table.string("component").primary();
            table.string("status").length(32);
            table.string("recent").length(64);
            table.timestamp("checked_at").nullable();
            table.big_integer("latency_ms").nullable();
            table.text("message").nullable();
            table.string("notified").length(32);
            table.timestamp("notified_at").nullable();
            table.big_integer("incident_id").nullable();
        })
        .await
}
