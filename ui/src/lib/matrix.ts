import type { AuthzMatrix, MatrixCell, Role } from "../api/types";

const ROLE_ORDER: Role[] = ["anonymous", "user", "other", "admin"];

export const ROLE_LABEL: Record<Role, string> = {
  anonymous: "Anonymous",
  user: "User",
  other: "Other user",
  admin: "Admin",
};

export type MatrixGrid = {
  /** `null` is the single column of a route with no owned resource. */
  owners: (Role | null)[];
  rows: { identity: Role; cells: (MatrixCell | null)[] }[];
  violations: number;
};

const order = (role: Role | null) => (role === null ? -1 : ROLE_ORDER.indexOf(role));

/** Who (rows) reached whose resource (columns). Missing combinations stay empty. */
export function toGrid(matrix: AuthzMatrix): MatrixGrid {
  const owners = [...new Set(matrix.cells.map((c) => c.resource_owner))].sort((a, b) => order(a) - order(b));
  const identities = [...new Set(matrix.cells.map((c) => c.identity))].sort((a, b) => order(a) - order(b));
  return {
    owners,
    rows: identities.map((identity) => ({
      identity,
      cells: owners.map((owner) => matrix.cells.find((c) => c.identity === identity && c.resource_owner === owner) ?? null),
    })),
    violations: matrix.cells.filter((c) => c.violation).length,
  };
}
