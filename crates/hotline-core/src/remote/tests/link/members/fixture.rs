//! A signed founding desktop, its paired server and local commands on either.
use super::*;
use crate::contract::HostPin;

pub(super) async fn pair() -> (Linked, Linked, HostPin, HostPin, String) {
    let home = desk("ada", "Ada").await;
    crate::spaces::ensure(&home.log).unwrap();
    home.remote.found_members().unwrap();
    let host = server("bob", "Bob").await;
    linked_by(&home, &host).await;
    until("host and Home have live signed rosters", || {
        knows_on(&home, &id(&host), "Bob") && knows_on(&host, &id(&home), "Ada")
    })
    .await;
    let view = home.remote.space_computers().await.unwrap();
    assert_eq!(view.home, Some(id(&home)));
    assert!(!view.offering);
    let member = |desk: &Linked| {
        let row = view.hosts.iter().find(|m| m.id == id(desk)).unwrap();
        HostPin {
            desk: row.id.clone(),
            admission: row.admission.clone(),
        }
    };
    let p = member(&host);
    let me = member(&home);
    (home, host, me, p, view.root)
}

#[cfg(unix)]
pub(super) async fn owner_command(
    desk: &Linked,
    cmd: &str,
    params: Value,
) -> Result<Value, String> {
    let agents = desk.remote.agents().unwrap();
    let mut parts = agents.parts.clone();
    parts.remote = Arc::downgrade(&desk.remote);
    let command = serde_json::from_value(json!({"cmd":cmd,"params":params})).unwrap();
    crate::wire::commands::run(command, &desk.log, &agents.room, &parts).await
}
