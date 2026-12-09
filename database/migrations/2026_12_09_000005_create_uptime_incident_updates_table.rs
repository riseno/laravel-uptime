use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("uptime_incident_updates", |table| {
            table.id();
            table
                .foreign_id("incident_id")
                .references("uptime_incidents")
                .cascade_on_delete();
            table.string("status").length(32);
            table.text("message");
            table.timestamp("created_at");
        })
        .await
}
