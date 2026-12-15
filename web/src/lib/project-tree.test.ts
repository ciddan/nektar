import { describe, expect, test } from 'vitest'
import {
  ancestry,
  canMoveInto,
  childrenOf,
  depthOf,
  heightOf,
  inside,
  pathOf,
  parentAt,
  placed,
  placeFrom,
  subtreeOf,
  treeOrder,
  type TreeNode,
} from './project-tree'

/** Thesis holds Chapter, which holds Notes; Garden holds Roses; Recipes is alone. In list order. */
const list: TreeNode[] = [
  { id: 'notes', parentId: 'chapter' },
  { id: 'garden', parentId: null },
  { id: 'thesis' },
  { id: 'roses', parentId: 'garden' },
  { id: 'chapter', parentId: 'thesis' },
  { id: 'recipes', parentId: null },
]

const ids = (nodes: readonly TreeNode[]) => nodes.map((p) => p.id)

describe('the tree', () => {
  test('children keep the list’s order; a missing parent is the same as none', () => {
    expect(ids(childrenOf(list, null))).toEqual(['garden', 'thesis', 'recipes'])
    expect(ids(childrenOf(list, 'thesis'))).toEqual(['chapter'])
    expect(childrenOf(list, 'recipes')).toEqual([])
  })

  test('a project’s path runs from the top down to it', () => {
    expect(ids(ancestry(list, 'notes'))).toEqual(['notes', 'chapter', 'thesis'])
    expect(ids(pathOf(list, 'notes'))).toEqual(['thesis', 'chapter', 'notes'])
    expect(pathOf(list, null)).toEqual([])
    expect(pathOf(list, 'gone')).toEqual([])
    expect(depthOf(list, 'thesis')).toBe(1)
    expect(depthOf(list, 'notes')).toBe(3)
  })

  test('a loop, which the server never makes, doesn’t hang the page', () => {
    const loop = [
      { id: 'a', parentId: 'b' },
      { id: 'b', parentId: 'a' },
    ]
    expect(ids(ancestry(loop, 'a'))).toEqual(['a', 'b'])
    expect(ids(subtreeOf(loop, 'a'))).toEqual(['a', 'b'])
  })

  test('a subtree is the project and everything inside it; height counts its levels', () => {
    expect(ids(subtreeOf(list, 'thesis'))).toEqual(['thesis', 'chapter', 'notes'])
    expect(ids(subtreeOf(list, 'recipes'))).toEqual(['recipes'])
    expect(heightOf(list, 'thesis')).toBe(3)
    expect(heightOf(list, 'garden')).toBe(2)
    expect(heightOf(list, 'recipes')).toBe(1)
  })

  test('tree order puts each project’s children right after it', () => {
    expect(treeOrder(list).map(({ project, depth }) => `${project.id}:${depth}`)).toEqual([
      'garden:0',
      'roses:1',
      'thesis:0',
      'chapter:1',
      'notes:2',
      'recipes:0',
    ])
  })
})

describe('moving a project', () => {
  test('never into itself or anything inside it', () => {
    expect(canMoveInto(list, 'thesis', 'thesis')).toBe(false)
    expect(canMoveInto(list, 'thesis', 'chapter')).toBe(false)
    expect(canMoveInto(list, 'thesis', 'notes')).toBe(false)
    expect(canMoveInto(list, 'thesis', null)).toBe(true)
    expect(canMoveInto(list, 'thesis', 'gone')).toBe(false)
  })

  test('never deeper than three levels', () => {
    expect(canMoveInto(list, 'recipes', 'chapter')).toBe(true)
    expect(canMoveInto(list, 'recipes', 'notes')).toBe(false)
    // Garden holds Roses: two levels, which fit inside a top project but not a second-level one
    expect(canMoveInto(list, 'garden', 'recipes')).toBe(true)
    expect(canMoveInto(list, 'garden', 'chapter')).toBe(false)
    expect(canMoveInto(list, 'thesis', 'recipes')).toBe(false)
  })

  test('into a project puts it first among that project’s children', () => {
    const moved = placed(list, 'recipes', { into: 'thesis' })
    expect(moved.find((p) => p.id === 'recipes')?.parentId).toBe('thesis')
    expect(ids(childrenOf(moved, 'thesis'))).toEqual(['recipes', 'chapter'])
    expect(ids(childrenOf(moved, null))).toEqual(['garden', 'thesis'])
  })

  test('before or after a project puts it beside it, in that project’s parent', () => {
    const before = placed(list, 'notes', { before: 'thesis' })
    expect(before.find((p) => p.id === 'notes')?.parentId).toBeNull()
    expect(ids(childrenOf(before, null))).toEqual(['garden', 'notes', 'thesis', 'recipes'])
    const after = placed(list, 'recipes', { after: 'garden' })
    expect(ids(childrenOf(after, null))).toEqual(['garden', 'recipes', 'thesis'])
    const end = placed(list, 'roses', { end: true })
    expect(ids(childrenOf(end, null))).toEqual(['garden', 'thesis', 'recipes', 'roses'])
    expect(childrenOf(end, 'garden')).toEqual([])
  })

  test('a drag’s target names its place, and the place its parent', () => {
    expect(placeFrom('into:thesis')).toEqual({ into: 'thesis' })
    expect(placeFrom('before:a:b')).toEqual({ before: 'a:b' })
    expect(placeFrom('after:x')).toEqual({ after: 'x' })
    expect(placeFrom('end')).toEqual({ end: true })
    expect(placeFrom('project:x')).toBeNull()
    expect(placeFrom('into:')).toBeNull()
    expect(placeFrom(null)).toBeNull()
    expect(parentAt(list, { before: 'notes' })).toBe('chapter')
    expect(parentAt(list, { after: 'garden' })).toBeNull()
    expect(parentAt(list, { into: 'roses' })).toBe('roses')
    expect(parentAt(list, { end: true })).toBeNull()
  })

  test('a place it can’t go leaves the list as it was', () => {
    expect(placed(list, 'thesis', { into: 'notes' })).toEqual(list)
    expect(placed(list, 'garden', { before: 'notes' })).toEqual(list)
    expect(placed(list, 'thesis', { before: 'thesis' })).toEqual(list)
  })
})

test('what’s inside a project, in words', () => {
  expect(inside(0, 1)).toBe('1 chat')
  expect(inside(0, 7)).toBe('7 chats')
  expect(inside(2, 9)).toBe('2 projects and 9 chats')
  expect(inside(1, 0)).toBe('1 project')
  expect(inside(0, 0)).toBe('0 chats')
})
