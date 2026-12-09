use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("uptime_incidents", |table| {
            table.id();
            table.string("title");
            table.string("status").length(32);
            table.string("impact").length(32);
            table.text("components");
            table.boolean("automatic");
            table.timestamp("created_at");
            table.timestamp("updated_at");
            table.timestamp("resolved_at").nullable();

            table.index(["resolved_at"]);
        })
        .await
}
