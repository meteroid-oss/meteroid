import { CustomRole } from '@/rpc/api/rbac/v1/rbac_pb'

// Mirrors the server's delegation rule (`common_domain::role_grants`): a member grants, through
// a role, an invite or an assignment, only permissions they hold. UX only: the server decides.
export const canGrantCodes = (codes: readonly string[], has: (code: string) => boolean) =>
  codes.every(has)

// The built-in Owner role lists every permission, so granting it takes holding them all.
export const canGrantRole = (role: CustomRole | undefined, has: (code: string) => boolean) =>
  role !== undefined && canGrantCodes(role.permissionCodes, has)

export const BUILTIN_OWNER_ROLE_ID = 'system_admin'
export const BUILTIN_MEMBER_ROLE_ID = 'system_member'
