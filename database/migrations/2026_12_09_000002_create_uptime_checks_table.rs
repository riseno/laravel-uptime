use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("uptime_checks", |table| {
            table.id();
            table.string("component");
            table.timestamp("checked_at");
            table.string("verdict").length(32);
            table.string("status").length(32);
            table.big_integer("probes");
            table.big_integer("probes_up");
            table.big_integer("latency_ms").nullable();
            table.text("message").nullable();
            table.boolean("maintenance");

            table.index(["component", "checked_at"]);
            table.index(["checked_at"]);
        })
        .await
}
