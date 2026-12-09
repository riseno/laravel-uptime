use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("uptime_maintenances", |table| {
            table.id();
            table.string("title");
            table.text("message").nullable();
            table.text("components");
            table.timestamp("starts_at");
            table.timestamp("ends_at");

            table.index(["ends_at"]);
        })
        .await
}
