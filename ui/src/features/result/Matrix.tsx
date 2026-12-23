import { WarningOctagonIcon } from "@phosphor-icons/react";
import type { AuthzMatrix, MatrixCell } from "../../api/types";
import { cx, Empty, Panel, Prose } from "../../components/ui";
import { matrixVerdict, ROLE_LABEL, toGrid } from "../../lib/matrix";

const ACTUAL = { allow: "Allowed", deny: "Denied", unknown: "Unclear" } as const;
const EXPECTED = { allow: "should be allowed", deny: "should be denied", unknown: "no expectation" } as const;

export function Matrix({ matrix }: { matrix: AuthzMatrix | null }) {
  if (!matrix || !matrix.cells.length) {
    return (
      <Empty title="No access matrix for this run">
        It is built by the authorization suite from the identities in proofcell.json.
      </Empty>
    );
  }
  const grid = toGrid(matrix);
  return (
    <Panel
      title="Who can reach what"
      actions={
        <span className={cx("text-sm font-semibold", grid.violations ? "text-critical" : "text-ink-3")}>
          {matrixVerdict(grid)}
        </span>
      }
    >
      <div className="max-w-3xl overflow-x-auto px-4 py-3">
        <table className="w-full min-w-[20rem] border-collapse text-sm">
          <caption className="mb-2 text-left text-sm text-ink-3">
            Rows are who sent the request. Expectations: <Prose text={matrix.basis} />.
          </caption>
          <thead>
            <tr>
              <th scope="col" className="border border-line bg-raised px-2 py-1.5 text-left font-medium">
                Sent as
              </th>
              {grid.owners.map((owner) => (
                <th key={owner ?? "none"} scope="col" className="border border-line bg-raised px-2 py-1.5 text-left font-medium">
                  {owner ? `${ROLE_LABEL[owner]}'s resource` : "This endpoint"}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {grid.rows.map((row) => (
              <tr key={row.identity}>
                <th scope="row" className="border border-line bg-raised px-2 py-1.5 text-left font-medium">
                  {ROLE_LABEL[row.identity]}
                </th>
                {row.cells.map((cell, i) => (
                  <Cell key={grid.owners[i] ?? "none"} cell={cell} />
                ))}
              </tr>
            ))}
          </tbody>
        </table>
        {!grid.judged && (
          <p className="mt-2 text-sm text-ink-3">
            Nothing says who should be allowed, so these answers show what happened and nothing more. Set{" "}
            <span className="font-mono">access</span> in proofcell.json to have them judged.
          </p>
        )}
        {matrix.basis.includes("guess") && (
          <p className="mt-2 text-sm text-ink-3">
            The expected access was guessed. Set <span className="font-mono">access</span> in proofcell.json to state it.
          </p>
        )}
      </div>
    </Panel>
  );
}

function Cell({ cell }: { cell: MatrixCell | null }) {
  if (!cell) return <td className="border border-line px-2 py-1.5 text-ink-3">Not tried</td>;
  const matches = cell.expected !== "unknown" && cell.expected === cell.actual;
  return (
    <td className={cx("border px-2 py-1.5 align-top", cell.violation ? "border-2 border-critical bg-critical/15" : "border-line")}>
      <span className={cx("flex items-center gap-1 font-semibold", cell.violation && "text-critical")}>
        {cell.violation && <WarningOctagonIcon aria-hidden weight="fill" className="size-4 shrink-0" />}
        {ACTUAL[cell.actual]}
        {cell.status !== null && <span className="ml-1 font-mono text-xs font-normal text-ink-3">{cell.status}</span>}
      </span>
      <span className={cx("block text-xs", cell.violation ? "text-critical" : "text-ink-3")}>
        {cell.violation ? "Violation: should be denied" : matches ? "as expected" : EXPECTED[cell.expected]}
      </span>
    </td>
  );
}
