export function indexThread(turns) {
  const byId = new Map()
  const children = new Map()
  const longest = new Map()
  for (const turn of turns) {
    byId.set(turn.id, turn)
    if (!children.has(turn.parent_id)) children.set(turn.parent_id, [])
    children.get(turn.parent_id).push(turn)
  }
  for (const turn of [...turns].reverse()) {
    let best = { length: 0, leaf: turn }
    for (const child of children.get(turn.id) ?? []) {
      const candidate = longest.get(child.id)
      if (candidate.length + 1 > best.length ||
          (candidate.length + 1 === best.length && candidate.leaf.ordinal > best.leaf.ordinal)) {
        best = { length: candidate.length + 1, leaf: candidate.leaf }
      }
    }
    longest.set(turn.id, best)
  }
  return { byId, children, longest }
}

export function latestLeaf(tree, id = null) {
  let selected = id
  for (let next = tree.children.get(selected)?.at(-1); next; next = tree.children.get(selected)?.at(-1)) {
    selected = next.id
  }
  return selected
}

export function threadPath(tree, id) {
  const path = []
  for (let turn = tree.byId.get(id); turn; turn = tree.byId.get(turn.parent_id)) path.push(turn)
  return path.reverse()
}
