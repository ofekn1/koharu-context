import { create } from 'zustand'

export type SidebarPanel = 'chapter' | 'properties' | 'ask'

/** The right sidebar's open tab, a store so a tab can send the user to another, as Review's list
 * sends a selection of lines to Properties to be tagged. */
export const useSidebar = create<{
  panel: SidebarPanel
  setPanel: (panel: SidebarPanel) => void
}>((set) => ({
  panel: 'properties',
  setPanel: (panel) => set({ panel }),
}))
