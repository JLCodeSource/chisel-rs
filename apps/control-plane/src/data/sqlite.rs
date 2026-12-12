//! The MVP's storage: one SQLite file (decision 0023 §2.3). SQLite holds only the service's own
//! index and state; models, bundles and releases stay blobs in their own forms (C2, C3).

use std::path::Path;
use std::sync::Mutex;

use rusqlite::Connection;

use super::{
    AuditEvent, AuditRow, Ca, Error, Fleet, Lifetime, LoginRecord, NewOperator, Operator, Result,
    Session, SessionKind, Storage, TenantScope,
};
use crate::ids::{CaId, FleetId, OperatorId, SessionId, TenantId};
use crate::roles::Role;

/// A SQLite database.
pub struct Sqlite {
    conn: Mutex<Connection>,
}

impl Sqlite {
    /// Opens (creating if need be) the database at `path`, or an in-memory one for `None`, and
    /// brings its schema up to date.
    pub fn open(path: Option<&Path>) -> Result<Sqlite> {
        let _ = path;
        todo!()
    }
}

#[allow(unused_variables)]
impl Storage for Sqlite {
    fn tenant_count(&self) -> Result<u64> {
        todo!()
    }

    fn create_tenant(
        &self,
        name: &str,
        owner: NewOperator,
        now: u64,
    ) -> Result<(TenantId, OperatorId)> {
        todo!()
    }

    fn login_record(&self, tenant: &str, operator: &str) -> Result<Option<LoginRecord>> {
        todo!()
    }

    fn create_session(
        &self,
        record: &LoginRecord,
        kind: SessionKind,
        token_hash: &str,
        now: u64,
        lifetime: Lifetime,
        event: AuditEvent,
    ) -> Result<SessionId> {
        todo!()
    }

    fn audit_refusal(&self, record: &LoginRecord, event: AuditEvent, now: u64) -> Result<()> {
        todo!()
    }

    fn session(&self, token_hash: &str, now: u64) -> Result<Option<(TenantScope, Session)>> {
        todo!()
    }

    fn create_scoped_session(
        &self,
        scope: TenantScope,
        operator: OperatorId,
        kind: SessionKind,
        token_hash: &str,
        now: u64,
        lifetime: Lifetime,
    ) -> Result<SessionId> {
        todo!()
    }

    fn set_auth_time(&self, scope: TenantScope, session: SessionId, now: u64) -> Result<()> {
        todo!()
    }

    fn revoke_session(&self, scope: TenantScope, session: SessionId) -> Result<()> {
        todo!()
    }

    fn revoke_sessions_of(&self, scope: TenantScope, operator: OperatorId) -> Result<()> {
        todo!()
    }

    fn operator(&self, scope: TenantScope, id: OperatorId) -> Result<Operator> {
        todo!()
    }

    fn members(&self, scope: TenantScope) -> Result<Vec<Operator>> {
        todo!()
    }

    fn add_member(&self, scope: TenantScope, operator: NewOperator, now: u64) -> Result<OperatorId> {
        todo!()
    }

    fn set_role(&self, scope: TenantScope, id: OperatorId, role: Role) -> Result<()> {
        todo!()
    }

    fn remove_member(&self, scope: TenantScope, id: OperatorId) -> Result<()> {
        todo!()
    }

    fn add_ca(&self, scope: TenantScope, public_key: &str, now: u64) -> Result<CaId> {
        todo!()
    }

    fn cas(&self, scope: TenantScope) -> Result<Vec<Ca>> {
        todo!()
    }

    fn remove_ca(&self, scope: TenantScope, id: CaId) -> Result<()> {
        todo!()
    }

    fn revoke_key_id(&self, scope: TenantScope, key_id: &str, now: u64) -> Result<()> {
        todo!()
    }

    fn revoked_key_ids(&self, scope: TenantScope) -> Result<Vec<String>> {
        todo!()
    }

    fn create_fleet(&self, scope: TenantScope, name: &str, now: u64) -> Result<FleetId> {
        todo!()
    }

    fn fleet(&self, scope: TenantScope, id: FleetId) -> Result<Fleet> {
        todo!()
    }

    fn fleets(&self, scope: TenantScope) -> Result<Vec<Fleet>> {
        todo!()
    }

    fn audit(&self, scope: TenantScope, event: AuditEvent, now: u64) -> Result<()> {
        todo!()
    }

    fn audit_log(&self, scope: TenantScope) -> Result<Vec<AuditRow>> {
        todo!()
    }
}

/// The hostile second tenant (0023 §3): every scoped function, called with tenant B's scope on
/// tenant A's records, finds nothing and changes nothing.
#[cfg(test)]
mod tests {
    use ssh_key::private::Ed25519Keypair;
    use ssh_key::PrivateKey;

    use super::*;

    fn key(seed: u8) -> String {
        let key = PrivateKey::from(Ed25519Keypair::from_seed(&[seed; 32]));
        key.public_key().to_openssh().unwrap()
    }

    fn owner(name: &str, seed: u8) -> NewOperator {
        NewOperator { name: name.into(), role: Role::TenantOwner, keys: vec![key(seed)] }
    }

    const LIFE: Lifetime = Lifetime { expires: 2_000, idle: None };

    /// Tenant A with one of everything, and tenant B with only its owner.
    struct Two {
        db: Sqlite,
        a: TenantScope,
        b: TenantScope,
        a_owner: OperatorId,
        a_viewer: OperatorId,
        a_fleet: FleetId,
        a_ca: CaId,
        a_session: SessionId,
    }

    fn two() -> Two {
        let db = Sqlite::open(None).unwrap();
        let (a, a_owner) = db.create_tenant("alpha", owner("ann", 1), 100).unwrap();
        let (b, _) = db.create_tenant("beta", owner("bob", 2), 100).unwrap();
        let (a, b) = (TenantScope::new(a), TenantScope::new(b));
        let viewer = NewOperator { name: "val".into(), role: Role::Viewer, keys: vec![key(3)] };
        let a_viewer = db.add_member(a, viewer, 100).unwrap();
        let a_fleet = db.create_fleet(a, "edge", 100).unwrap();
        let a_ca = db.add_ca(a, &key(4), 100).unwrap();
        db.revoke_key_id(a, "ann-old", 100).unwrap();
        db.audit(a, event("member.add"), 100).unwrap();
        let a_session =
            db.create_scoped_session(a, a_owner, SessionKind::Cli, "hash-a", 100, LIFE).unwrap();
        Two { db, a, b, a_owner, a_viewer, a_fleet, a_ca, a_session }
    }

    fn event(action: &str) -> AuditEvent {
        AuditEvent { actor: "test".into(), action: action.into(), ..AuditEvent::default() }
    }

    #[test]
    fn b_reads_none_of_a_by_id() {
        let t = two();
        assert_eq!(t.db.operator(t.b, t.a_owner), Err(Error::NotFound));
        assert_eq!(t.db.fleet(t.b, t.a_fleet), Err(Error::NotFound));
        assert_eq!(t.db.operator(t.b, OperatorId::random()), Err(Error::NotFound));
        assert_eq!(t.db.fleet(t.b, FleetId::random()), Err(Error::NotFound));
        assert_eq!(t.db.operator(t.a, t.a_owner).unwrap().name, "ann");
    }

    #[test]
    fn b_lists_none_of_a() {
        let t = two();
        let names: Vec<_> = t.db.members(t.b).unwrap().into_iter().map(|o| o.name).collect();
        assert_eq!(names, ["bob"]);
        assert!(t.db.fleets(t.b).unwrap().is_empty());
        assert!(t.db.cas(t.b).unwrap().is_empty());
        assert!(t.db.revoked_key_ids(t.b).unwrap().is_empty());
        assert!(t.db.audit_log(t.b).unwrap().iter().all(|r| r.event.action != "member.add"));
        assert_eq!(t.db.members(t.a).unwrap().len(), 2);
    }

    #[test]
    fn b_changes_none_of_a() {
        let t = two();
        assert_eq!(t.db.set_role(t.b, t.a_viewer, Role::TenantOwner), Err(Error::NotFound));
        assert_eq!(t.db.remove_member(t.b, t.a_viewer), Err(Error::NotFound));
        assert_eq!(t.db.remove_ca(t.b, t.a_ca), Err(Error::NotFound));
        assert_eq!(t.db.set_auth_time(t.b, t.a_session, 500), Err(Error::NotFound));
        assert_eq!(t.db.revoke_session(t.b, t.a_session), Err(Error::NotFound));
        assert_eq!(t.db.revoke_sessions_of(t.b, t.a_owner), Err(Error::NotFound));
        let made = t.db.create_scoped_session(t.b, t.a_owner, SessionKind::Cli, "h", 100, LIFE);
        assert_eq!(made, Err(Error::NotFound));

        assert_eq!(t.db.operator(t.a, t.a_viewer).unwrap().role, Role::Viewer);
        assert_eq!(t.db.cas(t.a).unwrap().len(), 1);
        let (scope, session) = t.db.session("hash-a", 200).unwrap().unwrap();
        assert_eq!((scope, session.auth_time), (t.a, 100));
    }

    #[test]
    fn names_and_chains_are_per_tenant() {
        let t = two();
        t.db.create_fleet(t.b, "edge", 100).unwrap();
        assert_eq!(t.db.create_fleet(t.a, "edge", 100), Err(Error::Conflict("name taken")));
        t.db.audit(t.b, event("fleet.create"), 100).unwrap();
        let b_log = t.db.audit_log(t.b).unwrap();
        assert_eq!(b_log.last().unwrap().seq, b_log.len() as u64);
        assert_eq!(crate::audit::verify(&b_log), Ok(()));
        assert_eq!(crate::audit::verify(&t.db.audit_log(t.a).unwrap()), Ok(()));
    }

    #[test]
    fn a_session_resolves_to_its_own_tenant_only() {
        let t = two();
        assert_eq!(t.db.session("hash-a", 200).unwrap().unwrap().0, t.a);
        assert_eq!(t.db.session("hash-b", 200).unwrap(), None);
    }

    #[test]
    fn a_login_record_carries_only_its_tenants_policy() {
        let t = two();
        let a = t.db.login_record("alpha", "ann").unwrap().unwrap();
        assert_eq!((a.cas().len(), a.revoked_key_ids()), (1, &["ann-old".to_string()][..]));
        let b = t.db.login_record("beta", "bob").unwrap().unwrap();
        assert!(b.cas().is_empty() && b.revoked_key_ids().is_empty());
        assert!(t.db.login_record("beta", "ann").unwrap().is_none());
        assert!(t.db.login_record("gamma", "ann").unwrap().is_none());
    }

    #[test]
    fn a_session_ends_at_its_end_when_idle_and_when_revoked() {
        let t = two();
        let idle = Lifetime { expires: 10_000, idle: Some(50) };
        t.db.create_scoped_session(t.a, t.a_owner, SessionKind::Browser, "idle", 100, idle).unwrap();
        assert!(t.db.session("idle", 140).unwrap().is_some());
        assert!(t.db.session("idle", 180).unwrap().is_some(), "use moved its idle limit");
        assert!(t.db.session("idle", 231).unwrap().is_none());
        assert!(t.db.session("hash-a", 1_999).unwrap().is_some());
        assert!(t.db.session("hash-a", 2_000).unwrap().is_none());
        let fresh = Lifetime { expires: 9_000, idle: None };
        let s = t.db.create_scoped_session(t.a, t.a_owner, SessionKind::Cli, "r", 100, fresh);
        t.db.revoke_session(t.a, s.unwrap()).unwrap();
        assert!(t.db.session("r", 101).unwrap().is_none());
    }

    #[test]
    fn a_tenant_keeps_an_owner() {
        let t = two();
        let refused = Err(Error::Conflict("a tenant needs an owner"));
        assert_eq!(t.db.set_role(t.a, t.a_owner, Role::Viewer), refused);
        assert_eq!(t.db.remove_member(t.a, t.a_owner), refused);
        t.db.set_role(t.a, t.a_viewer, Role::TenantOwner).unwrap();
        t.db.set_role(t.a, t.a_owner, Role::Viewer).unwrap();
    }

    #[test]
    fn removing_a_member_ends_their_sessions() {
        let t = two();
        let s = t.db.create_scoped_session(t.a, t.a_viewer, SessionKind::Cli, "v", 100, LIFE);
        s.unwrap();
        t.db.remove_member(t.a, t.a_viewer).unwrap();
        assert!(t.db.session("v", 101).unwrap().is_none());
    }

    #[test]
    fn keys_that_do_not_parse_are_refused() {
        let t = two();
        let bad = NewOperator { name: "x".into(), role: Role::Viewer, keys: vec!["nope".into()] };
        assert!(matches!(t.db.add_member(t.a, bad, 100), Err(Error::Invalid(_))));
        assert!(matches!(t.db.add_ca(t.a, "nope", 100), Err(Error::Invalid(_))));
    }
}
