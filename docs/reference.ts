import { readFileSync, writeFileSync } from 'node:fs'

type Field = { name: string; type: string; usual: string; block: string; text: string }
type Item = { name: string; kind: 'struct' | 'choice'; text: string; fields: Field[] }

const source = readFileSync(new URL('../crates/transom-config/src/prelude.stav', import.meta.url), 'utf8')

const isOpen = (text: string) => (text.match(/[([{]/g) ?? []).length > (text.match(/[)\]}]/g) ?? []).length

function split(text: string, mark: string): string[] {
  const parts = ['']
  let depth = 0
  for (let at = 0; at < text.length; at++) {
    if ('([{<'.includes(text[at])) depth++
    if (')]}>'.includes(text[at])) depth--
    if (depth === 0 && text.startsWith(mark, at)) {
      parts.push('')
      at += mark.length - 1
    } else {
      parts[parts.length - 1] += text[at]
    }
  }
  return parts.map((part) => part.trim())
}

function field(line: string, text: string): Field {
  const [name, rest] = [line.slice(0, line.indexOf(':')), line.slice(line.indexOf(':') + 1)]
  const [declared, block = ''] = split(rest, ' block ')
  const [type, usual = ''] = split(declared, ' = ')
  return { name: name.trim(), type, usual, block, text }
}

function choice(line: string, text: string): Field {
  const [name] = line.split('(')
  return { name: name.trim(), type: line.replaceAll(/\s+/g, ' ').replaceAll('( ', '(').replaceAll(', )', ')'), usual: '', block: '', text }
}

function read(): Item[] {
  const items: Item[] = []
  const lines = source.split('\n')
  let text: string[] = []
  let item: Item | undefined
  const take = () => text.splice(0).join(' ').replaceAll(/\s+/g, ' ').trim()
  for (let at = 0; at < lines.length; at++) {
    let line = lines[at].trim()
    if (line.startsWith('##')) {
      text.push(line.slice(2).trim())
      continue
    }
    const whole = () => {
      while (isOpen(line)) line += ` ${lines[++at].trim()}`
      return line
    }
    const start = lines[at].match(/^(struct|type) (\w+)( =)?(.*)$/)
    if (start) {
      const [, kind, name, , rest] = start
      item = { name, kind: kind === 'struct' ? 'struct' : 'choice', text: take(), fields: [] }
      items.push(item)
      const inner = rest.match(/^\s*\{ (.+) \}$/)
      if (inner) item.fields = split(inner[1], ',').map((part) => field(part, ''))
      else if (item.kind === 'choice' && rest) item.fields = split(rest.trim(), '|').map((part) => choice(part, ''))
    } else if (line.startsWith('check ')) {
      while (lines[at + 1].startsWith('    ')) at++
      text = []
    } else if (item && line.startsWith('| ')) {
      item.fields.push(choice(whole().slice(2), take()))
    } else if (item?.kind === 'struct' && /^\w+:/.test(line)) {
      item.fields.push(field(whole(), take()))
    }
  }
  return items
}

const items = read()
const known = new Map(items.map((item) => [item.name, item]))
const code = (text: string) => (text ? `\`${text}\`` : '')
const cell = (text: string) => text.replaceAll('|', '\\|')

const used = (item: Item) =>
  new Set(item.fields.flatMap((field) => (field.type.match(/\w+/g) ?? []).filter((name) => known.has(name) && name !== item.name)))

function reach(start: string, except: Set<string> = new Set()): Set<string> {
  const found = new Set<string>()
  const waiting = [start]
  for (let name = waiting.pop(); name; name = waiting.pop()) {
    if (found.has(name) || except.has(name)) continue
    found.add(name)
    waiting.push(...used(known.get(name)!))
  }
  return found
}

function limits(type: string): [string, string] {
  const [base, limit = ''] = type.replace(/^Option<(.*)>$/, '$1').split(' where ')
  const range = limit.match(/^(.+)\.\.=(.+)$/)
  if (range) return [base, `${range[1]} to ${range[2]}`]
  return [base, limit === 'nonEmpty' ? 'not empty' : '']
}

function settings(item: Item, page: (name: string) => string): string {
  const rows = item.fields.map((field) => {
    const [base, limit] = limits(field.type)
    const link = (name: string) => `[${name}](${page(name)})`
    const links = [...new Set(base.match(/\w+/g))].filter((name) => known.has(name)).map(link)
    const type = (known.has(base) ? [link(base)] : [code(base), limit, ...links]).filter(Boolean).join('<br>')
    const block = field.block ? `Also as \`${field.block} NAME { }\`.` : ''
    const usual = field.usual || (field.type.startsWith('Option<') ? '' : 'needed')
    const said = [field.text, block].filter(Boolean).join(' ')
    return `| \`${field.name}\` | ${cell(type)} | ${cell(usual === 'needed' ? usual : code(usual))} | ${cell(said)} |`
  })
  return ['| Setting | Type | Without it | What it does |', '| --- | --- | --- | --- |', ...rows].join('\n')
}

function choices(item: Item): string {
  if (item.fields.every((field) => !field.text)) return item.fields.map((field) => `- ${code(field.type)}`).join('\n')
  const rows = item.fields.map((field) => `| ${cell(code(field.type))} | ${cell(field.text)} |`)
  return [`| ${item.name === 'Action' ? 'Action' : 'Choice'} | What it does |`, '| --- | --- |', ...rows].join('\n')
}

function section(item: Item, page: (name: string) => string): string {
  const body = item.kind === 'struct' ? settings(item, page) : choices(item)
  return [`## ${item.name}`, item.text, body].filter(Boolean).join('\n\n')
}

const actions = reach('Action')
const inSettings = reach('Config', new Set(['Action']))
const inActions = [...actions].filter((name) => !inSettings.has(name))
const place = (name: string) => `${inActions.includes(name) ? '/reference/actions' : '/reference/settings'}#${name.toLowerCase()}`

const pages: [string, string, string, Item[]][] = [
  [
    'settings',
    'Settings',
    'Every setting of the configuration file, with its type and the value that it has without you. The file `transom.stav` contains the settings of [Config](#config). The other sections describe what belongs into them.',
    items.filter((item) => inSettings.has(item.name)),
  ],
  [
    'actions',
    'Actions',
    'Everything that a [bind](/configuration/binds) or `transom msg do` can do. What is in parentheses with a `=` can be left out. The types of the rest are below, or among the [settings](/reference/settings).',
    items.filter((item) => inActions.includes(item.name)).sort((a, b) => Number(b.name === 'Action') - Number(a.name === 'Action')),
  ],
]

for (const [file, title, text, list] of pages) {
  const sections = list.map((item) => section(item, place))
  const page = [`# ${title}`, text, ...sections].join('\n\n')
  writeFileSync(new URL(`reference/${file}.md`, import.meta.url), `${page}\n`)
}
