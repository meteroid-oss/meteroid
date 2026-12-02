//! Delegated governance: a member never hands out, through a role, an invite or an
//! assignment, a permission they do not hold themselves.

use crate::rbac::{Permission, RolePermissions};

/// The admin wildcard, or a set naming every permission.
pub fn holds_everything(actor: &RolePermissions) -> bool {
    Permission::ALL.into_iter().all(|p| actor.contains(p))
}

/// The permissions of `granted` that `actor` does not hold; empty when the actor may grant it.
/// The wildcard also carries permissions added later, so only a holder of everything grants it.
pub fn ungrantable(actor: &RolePermissions, granted: &RolePermissions) -> Vec<Permission> {
    let wanted: &[Permission] = match granted {
        RolePermissions::All => &Permission::ALL,
        RolePermissions::Set(set) => set,
    };
    let mut missing: Vec<Permission> = Vec::new();
    for permission in wanted {
        if !actor.contains(*permission) && !missing.contains(permission) {
            missing.push(*permission);
        }
    }
    missing
}

pub fn can_grant(actor: &RolePermissions, granted: &RolePermissions) -> bool {
    ungrantable(actor, granted).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(permissions: &[Permission]) -> RolePermissions {
        RolePermissions::Set(permissions.to_vec())
    }

    #[test]
    fn only_a_holder_of_everything_grants_the_wildcard() {
        assert!(can_grant(&RolePermissions::All, &RolePermissions::All));
        assert!(can_grant(&set(&Permission::ALL), &RolePermissions::All));
        assert!(!can_grant(
            &RolePermissions::member_default(),
            &RolePermissions::All
        ));
        for permission in Permission::ALL {
            let all_but_one: Vec<Permission> = Permission::ALL
                .into_iter()
                .filter(|p| *p != permission)
                .collect();
            let actor = set(&all_but_one);
            if actor.contains(permission) {
                // A read implied by a manage the actor holds is not missing.
                assert!(holds_everything(&actor));
                continue;
            }
            assert!(!holds_everything(&actor), "{}", permission.code());
            assert_eq!(ungrantable(&actor, &RolePermissions::All), vec![permission]);
        }
    }

    #[test]
    fn a_role_or_assignment_must_be_a_subset_of_the_actor() {
        for granted in Permission::ALL {
            for held in Permission::ALL {
                let allowed = can_grant(&set(&[held]), &set(&[granted]));
                assert_eq!(
                    allowed,
                    set(&[held]).contains(granted),
                    "{} granting {}",
                    held.code(),
                    granted.code()
                );
            }
            assert!(can_grant(&RolePermissions::All, &set(&[granted])));
            assert!(!can_grant(&RolePermissions::none(), &set(&[granted])));
        }
        // The empty role is always grantable.
        assert!(can_grant(
            &RolePermissions::none(),
            &RolePermissions::none()
        ));
    }

    #[test]
    fn manage_held_covers_its_read_but_never_the_reverse() {
        for read in Permission::ALL {
            if let Some(manage) = read.implied_by_manage() {
                assert!(can_grant(&set(&[manage]), &set(&[read])));
                assert_eq!(
                    ungrantable(&set(&[read]), &set(&[read, manage])),
                    vec![manage]
                );
            }
        }
    }

    #[test]
    fn a_governance_holder_cannot_extend_their_own_role() {
        // The role a `roles:manage` or `members:manage` holder has: one governance code and
        // whatever else. Adding any code beyond it is refused, governance codes included.
        for governance in Permission::GOVERNANCE {
            let held = set(&[governance]);
            for added in Permission::ALL {
                let extended = set(&[governance, added]);
                let missing = ungrantable(&held, &extended);
                if held.contains(added) {
                    assert!(missing.is_empty());
                } else {
                    assert_eq!(missing, vec![added]);
                }
            }
        }
    }

    #[test]
    fn a_member_grants_the_member_default_but_not_governance() {
        let member = RolePermissions::member_default();
        assert!(can_grant(&member, &RolePermissions::member_default()));
        for governance in Permission::GOVERNANCE {
            assert_eq!(ungrantable(&member, &set(&[governance])), vec![governance]);
        }
        // Repeated codes are reported once.
        let governance = Permission::GOVERNANCE[0];
        assert_eq!(
            ungrantable(&member, &set(&[governance, governance])),
            vec![governance]
        );
    }
}
