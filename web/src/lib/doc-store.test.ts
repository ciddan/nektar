import { describe, expect, it } from 'vitest'
import { documentMatches, documentsByType, type DocumentSummary } from './doc-store.svelte'

const summary = (document_type: string, topic: string, more: Partial<DocumentSummary> = {}) => ({
  id: `${document_type}/${topic}`,
  document_type,
  topic,
  aliases: [],
  version: 1,
  updated: 0,
  keys: [],
  files: 0,
  ...more,
})

describe('the documents list', () => {
  it('groups the documents by type, the types in order and each in the order given', () => {
    const items = [
      summary('recipe', 'Quiche'),
      summary('character_bible', 'Jenny'),
      summary('recipe', 'Apple pie'),
    ]
    expect(
      documentsByType(items).map(([type, of]) => [type, of.map((item) => item.topic)]),
    ).toEqual([
      ['character_bible', ['Jenny']],
      ['recipe', ['Quiche', 'Apple pie']],
    ])
    expect(documentsByType([])).toEqual([])
  })

  it('finds a document by its topic, other names, type or top keys, case aside', () => {
    const jenny = summary('character_bible', 'Jenny', { aliases: ['Jen'], keys: ['outfits'] })
    expect(documentMatches(jenny, '')).toBe(true)
    expect(documentMatches(jenny, ' jenn ')).toBe(true)
    expect(documentMatches(jenny, 'JEN')).toBe(true)
    expect(documentMatches(jenny, 'bible')).toBe(true)
    expect(documentMatches(jenny, 'outfit')).toBe(true)
    expect(documentMatches(jenny, 'quiche')).toBe(false)
  })
})
