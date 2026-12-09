use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("uptime_days", |table| {
            table.string("component");
            table.date("day");
            table.big_integer("probes");
            table.big_integer("probes_up");
            table.big_integer("operational");
            table.big_integer("degraded");
            table.big_integer("partial");
            table.big_integer("major");
            table.big_integer("maintenance");

            table.primary(["component", "day"]);
            table.index(["day"]);
        })
        .await
}
