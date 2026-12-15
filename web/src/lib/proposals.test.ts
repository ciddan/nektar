import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { Proposal, ProposalView, StoredDocument } from './doc-store.svelte'

const proposal = (id: string, more: Partial<Proposal> = {}): Proposal => ({
  id,
  document_type: 'recipe',
  topic: 'Quiche',
  document_id: null,
  base_version: null,
  document: { serves: 4 },
  files: [],
  why: 'you described it',
  conversation: 'c',
  message: 'm',
  step: 0,
  state: 'pending',
  version: null,
  edited: false,
  created: 1,
  settled: null,
  ...more,
})

const quiche: StoredDocument = {
  id: 'q',
  document_type: 'recipe',
  topic: 'Quiche',
  version: 2,
  document: { serves: 2 },
  files: [],
  created: 1,
  updated: 1,
}

const server = { approved: [] as [string, unknown][], rejected: [] as string[] }

vi.mock('./store-api', () => ({
  getProposals: async () => [proposal('a'), proposal('b')],
  getDocument: async () => quiche,
  async postApproval(id: string, edited: unknown) {
    server.approved.push([id, edited])
    return {
      proposal: proposal(id, { state: 'approved', version: 3, edited: !!edited, settled: 2 }),
      document: { ...quiche, version: 3 },
    }
  },
  async postRejection(id: string) {
    server.rejected.push(id)
    return proposal(id, { state: 'rejected', settled: 2 })
  },
}))

const store = await import('./doc-store.svelte')

describe('proposals', () => {
  beforeEach(async () => {
    server.approved = []
    server.rejected = []
    store.proposals.settled = {}
    await store.loadProposals()
  })

  it('leave the list that waits once settled, and are kept as settled for their cards', async () => {
    expect(store.proposals.pending.map((p) => p.id)).toEqual(['a', 'b'])
    await store.approveProposal('a')
    expect(server.approved).toEqual([['a', null]])
    expect(store.proposals.pending.map((p) => p.id)).toEqual(['b'])
    expect(store.proposals.settled.a?.state).toBe('approved')
    expect(store.documents.items.find((d) => d.id === 'q')?.version).toBe(3)

    await store.rejectProposal('b')
    expect(server.rejected).toEqual(['b'])
    expect(store.proposals.pending).toEqual([])
    expect(store.proposals.settled.b?.state).toBe('rejected')
  })

  it('open to edit as the document they would be, against the document as it is', async () => {
    const view: ProposalView = {
      ...proposal('a', { document_id: 'q', base_version: 2 }),
      before: null,
      current_version: 2,
    }
    await store.editProposal(view)
    expect(store.editing.saved?.version).toBe(2)
    expect(store.editing.draft?.document).toEqual({ serves: 4 })
    expect(store.editing.proposal?.id).toBe('a')
    expect(store.hasChanges()).toBe(true)

    // a new document: nothing saved to compare with
    await store.editProposal({ ...view, document_id: null, base_version: null })
    expect(store.editing.saved).toMatchObject({ id: '', version: 0, document: {} })
    store.closeEditor()
    expect(store.editing.proposal).toBeNull()
  })
})
