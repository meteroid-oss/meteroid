import { ToolbarSelect } from '@/components/layouts'

export interface ProductLine {
  id: string
  name: string
}

/** The product line shown, in the card toolbar ("Product line Analytics"). */
export const LineSelect = ({
  lines,
  value,
  onChange,
}: {
  lines: ProductLine[]
  value: string | undefined
  onChange: (id: string) => void
}) =>
  // Most workspaces have one product line: there is nothing to pick, so nothing shows.
  lines.length < 2 ? null : (
    <ToolbarSelect
      label="Product line"
      value={value}
      options={lines.map(line => ({ value: line.id, label: line.name }))}
      onChange={onChange}
    />
  )
