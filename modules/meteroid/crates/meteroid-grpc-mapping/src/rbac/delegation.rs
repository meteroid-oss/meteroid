use common_domain::rbac::{Permission, RolePermissions};
use common_domain::role_grants::{holds_everything, ungrantable};
use tonic::Status;

fn codes(permissions: &[Permission]) -> String {
    permissions
        .iter()
        .map(|p| p.code())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Refuses to hand out `granted`, as a role, an invite or an assignment, beyond what `actor` holds.
pub fn ensure_can_grant(actor: &RolePermissions, granted: &RolePermissions) -> Result<(), Status> {
    if matches!(granted, RolePermissions::All) && !holds_everything(actor) {
        return Err(Status::permission_denied(
            "Only a member holding every permission can grant the Owner role.",
        ));
    }
    let missing = ungrantable(actor, granted);
    if missing.is_empty() {
        Ok(())
    } else {
        Err(Status::permission_denied(format!(
            "You can't grant permissions you don't hold: {}.",
            codes(&missing)
        )))
    }
}

/// Refuses to change `subject` (a member's role, a role) when it holds permissions `actor` lacks.
pub fn ensure_covers(
    actor: &RolePermissions,
    current: &RolePermissions,
    subject: &str,
) -> Result<(), Status> {
    let missing = ungrantable(actor, current);
    if missing.is_empty() {
        Ok(())
    } else {
        Err(Status::permission_denied(format!(
            "You can't change {subject}: it holds permissions you don't ({}).",
            codes(&missing)
        )))
    }
}

/// Refuses to edit or delete a role the actor holds, unless they hold every permission.
pub fn ensure_not_own_role(actor: &RolePermissions, holds_role: bool) -> Result<(), Status> {
    if holds_role && !holds_everything(actor) {
        Err(Status::permission_denied(
            "You can't edit or delete a role you hold yourself.",
        ))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tonic::Code;

    #[test]
    fn owner_is_granted_only_by_a_holder_of_everything() {
        let err = ensure_can_grant(&RolePermissions::member_default(), &RolePermissions::All)
            .unwrap_err();
        assert_eq!(err.code(), Code::PermissionDenied);
        assert!(ensure_can_grant(&RolePermissions::All, &RolePermissions::All).is_ok());
        assert!(
            ensure_can_grant(
                &RolePermissions::Set(Permission::ALL.to_vec()),
                &RolePermissions::All
            )
            .is_ok()
        );
    }

    #[test]
    fn the_refusal_names_the_missing_codes() {
        let governance = Permission::GOVERNANCE[0];
        let err = ensure_can_grant(
            &RolePermissions::member_default(),
            &RolePermissions::Set(vec![governance]),
        )
        .unwrap_err();
        assert_eq!(err.code(), Code::PermissionDenied);
        assert!(
            err.message().contains(governance.code()),
            "{}",
            err.message()
        );
    }

    #[test]
    fn a_member_with_more_access_than_the_actor_is_out_of_reach() {
        let actor = RolePermissions::Set(vec![Permission::GOVERNANCE[0]]);
        assert!(ensure_covers(&actor, &RolePermissions::All, "this member's role").is_err());
        assert!(ensure_covers(&actor, &RolePermissions::member_default(), "x").is_err());
        assert!(ensure_covers(&actor, &RolePermissions::none(), "x").is_ok());
        assert!(ensure_covers(&RolePermissions::All, &RolePermissions::All, "x").is_ok());
    }

    #[test]
    fn own_role_is_locked_unless_holding_everything() {
        let member = RolePermissions::member_default();
        assert!(ensure_not_own_role(&member, true).is_err());
        assert!(ensure_not_own_role(&member, false).is_ok());
        assert!(ensure_not_own_role(&RolePermissions::All, true).is_ok());
    }
}
