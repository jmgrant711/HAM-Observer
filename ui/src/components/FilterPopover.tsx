// ⚠️ THIS FILE IS ON THE MIGRATED LIST (i18n/hardcoded-strings.test.ts).
// Portaled filter menu: Band Activity and Stations used to paint every chip in the pane
// head, which stole a row (or two) from the list. One Filter button; the chips live here.
import * as RM from '@radix-ui/react-dropdown-menu'
import type { ReactNode } from 'react'

export function FilterPopover({
  label,
  title,
  active,
  ariaLabel,
  children,
}: {
  label: string
  title: string
  /** Lit when any filter is not at its default — so the closed button still says so. */
  active: boolean
  ariaLabel: string
  children: ReactNode
}) {
  return (
    <RM.Root modal={false}>
      <RM.Trigger asChild>
        <button
          type="button"
          className={`od-chip od-filter-menu${active ? ' active' : ''}`}
          aria-haspopup="menu"
          aria-label={ariaLabel}
          title={title}
        >
          {label}
        </button>
      </RM.Trigger>
      <RM.Portal>
        <RM.Content
          className="ui-menu filter-menu"
          sideOffset={4}
          align="start"
          collisionPadding={8}
          // Nested pickers (country exclude, hide-calls) portal their own .ui-menu; treating
          // those as "outside" would close this menu the moment the operator opens one.
          onInteractOutside={(e) => {
            const t = e.target as HTMLElement | null
            if (t?.closest('.ui-menu')) e.preventDefault()
          }}
        >
          <div style={{ zoom: 'var(--ui-zoom, 1)' }} className="filter-menu-body">
            {children}
          </div>
        </RM.Content>
      </RM.Portal>
    </RM.Root>
  )
}
