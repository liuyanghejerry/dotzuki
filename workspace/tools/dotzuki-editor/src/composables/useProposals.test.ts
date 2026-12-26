// Per-hunk diff selection — the reconstruction that backs "Apply selected".
import { describe, it, expect } from 'vitest'
import { diffHunks, applyHunks, useProposals, type DiffOp } from './useProposals'

const d = (type: DiffOp['type'], text: string): DiffOp => ({ type, text })

// before: A B C D      after: A X C D E
//               (edit hunk B→X)   (add hunk E at the end)
const diff: DiffOp[] = [
  d('ctx', 'A'),
  d('del', 'B'), d('add', 'X'),
  d('ctx', 'C'),
  d('ctx', 'D'),
  d('add', 'E'),
]

describe('useProposals.replace', () => {
  it('swaps the tray contents and re-seeds uids past the restored ones', () => {
    const tray = useProposals() // no persistKey: in-memory only
    tray.replace([
      { uid: 'p7', target: {}, title: 'restored', diff: [], before: null, after: 'x', status: 'pending' },
    ])
    expect(tray.proposals.value.map(p => p.uid)).toEqual(['p7'])
    tray.add({ target: {}, title: 'new', diff: [], after: 'y' })
    // uid continues past the restored p7 instead of colliding with it
    expect(tray.proposals.value.map(p => p.uid)).toEqual(['p7', 'p8'])
    tray.replace([])
    expect(tray.proposals.value).toEqual([])
  })
})

describe('useProposals.add — op threading', () => {
  it('carries a delete op through add and defaults missing ops to write', () => {
    const tray = useProposals()
    tray.add({ target: { kind: 'map-tilemap', map: 'Town', path: 'maps/Town/map.tmx.json' }, title: 'Delete tilemap of map "Town"', diff: [], before: '{"width":2}', after: '', op: 'delete' })
    tray.add({ target: { kind: 'scene', scene: 'Town', path: 'maps/Town/script.scene' }, title: 'Edit scene', diff: [], before: 'x', after: 'y' })
    expect(tray.proposals.value[0].op).toBe('delete')
    expect(tray.proposals.value[1].op).toBe('write') // absent → write (backwards compatible)
  })
})

describe('diffHunks / applyHunks', () => {
  it('groups changed runs into hunks bounded by context', () => {
    expect(diffHunks(diff)).toEqual([[1, 2], [5]])
  })
  it('accepting all hunks reproduces the full after', () => {
    expect(applyHunks(diff, new Set([0, 1]))).toBe(['A', 'X', 'C', 'D', 'E'].join('\n'))
  })
  it('accepting none reproduces before', () => {
    expect(applyHunks(diff, new Set())).toBe(['A', 'B', 'C', 'D'].join('\n'))
  })
  it('accepting only the first hunk applies B→X but drops the added E', () => {
    expect(applyHunks(diff, new Set([0]))).toBe(['A', 'X', 'C', 'D'].join('\n'))
  })
  it('accepting only the second hunk keeps B and adds E', () => {
    expect(applyHunks(diff, new Set([1]))).toBe(['A', 'B', 'C', 'D', 'E'].join('\n'))
  })
})

describe('useProposals.revertProposal — restore vs delete op', () => {
  it('sends op="restore" when reverting a proposal with a non-null backup and op="delete" when backup is null', async () => {
    const calls: any[] = []
    const origFetch = globalThis.fetch
    globalThis.fetch = (async (_url: any, init: any) => {
      calls.push(JSON.parse(String(init?.body ?? '{}')))
      return {
        ok: true,
        json: async () => ({ ok: true, backup: null, path: 'data/rules.ron' }),
      } as any
    }) as any
    try {
      const tray = useProposals()
      tray.replace([
        {
          uid: 'p1',
          target: { kind: 'rules', path: 'data/rules.ron' },
          title: 'Repair rules.ron',
          diff: [],
          before: 'Ruleset(broken',
          after: 'Ruleset()',
          status: 'applied',
          backup: 'Ruleset(broken',
        },
        {
          uid: 'p2',
          target: { kind: 'audio', file: 'music/New.json', path: 'data/audio/music/New.json' },
          title: 'Create track',
          diff: [],
          before: null,
          after: '{}',
          status: 'applied',
          backup: null,
        },
      ])
      await tray.revertProposal(tray.proposals.value[0]!)
      await tray.revertProposal(tray.proposals.value[1]!)
      expect(calls).toEqual([
        { target: { kind: 'rules', path: 'data/rules.ron' }, op: 'restore', after: 'Ruleset(broken' },
        { target: { kind: 'audio', file: 'music/New.json', path: 'data/audio/music/New.json' }, op: 'delete' },
      ])
      expect(tray.proposals.value[0]!.status).toBe('reverted')
      expect(tray.proposals.value[1]!.status).toBe('reverted')
    } finally {
      globalThis.fetch = origFetch
    }
  })
})
