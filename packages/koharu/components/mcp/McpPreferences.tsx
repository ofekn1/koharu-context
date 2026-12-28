'use client'

// The MCP server: the user's controls, and what to paste into Claude Code or LM Studio.

import { useEffect, useState } from 'react'

import {
  PreferencePage,
  PreferenceRow,
  PreferenceSection,
} from '@/components/preferences/PreferenceFields'
import { call } from '@/lib/backend'
import { commands, type McpSettings, type McpStatus } from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { Input } from '@koharu/ui/components/input'
import { Switch } from '@koharu/ui/components/switch'

const groups = [
  [
    'page_editing',
    'Page editing',
    'Write lines, add (with OCR), move, letter and delete blocks, and set the reading order',
  ],
  [
    'chapters',
    'Chapters',
    'List the series, set their text, glossary and fonts, open a chapter, read it, and look at its pages',
  ],
  ['pipeline', 'Pipeline', 'Run Detect, OCR, Translate and Inpaint'],
  [
    'checks',
    'Checks',
    'Find suspect lines, read lines again with another OCR engine, and flag a line for you',
  ],
  [
    'tags',
    'Tags',
    'Set the lines’ type, speaker and who they’re spoken to, and mark them reviewed',
  ],
  [
    'layout',
    'Pages and layers',
    'Rename, move and delete pages, restack and hide blocks, and read the whole project at once. Rarely needed, and each tool takes room in the agent’s context',
  ],
] as const

export function McpPreferences() {
  const [status, setStatus] = useState<McpStatus | null>(null)
  const [port, setPort] = useState('')
  const [copied, setCopied] = useState<string | null>(null)

  useEffect(() => {
    void call(commands.getMcpStatus)
      .then((status) => {
        setStatus(status)
        setPort(String(status.settings.port))
      })
      .catch(() => undefined)
  }, [])

  if (!status) return <p className='py-10 text-[12px] text-muted-foreground'>Loading…</p>

  const save = (settings: McpSettings) => {
    void call(commands.saveMcpSettings, settings)
      .then((saved) => {
        setStatus(saved)
        setPort(String(saved.settings.port))
      })
      .catch(() => undefined)
  }
  const settings = status.settings
  const copy = (label: string, text: string) => {
    void navigator.clipboard.writeText(text).then(() => {
      setCopied(label)
      window.setTimeout(() => setCopied(null), 1500)
    })
  }

  return (
    <PreferencePage
      title='MCP server'
      description='Lets an agent on this PC, such as Claude Code or a model in LM Studio, work in Koharu. It only accepts connections from this PC, with its token.'
    >
      <PreferenceSection title='Server'>
        <PreferenceRow
          title='On'
          description={
            status.error ?? (status.running ? `Listening on 127.0.0.1:${settings.port}` : 'Off')
          }
        >
          <Switch
            checked={settings.enabled}
            onCheckedChange={(enabled) => save({ ...settings, enabled })}
          />
        </PreferenceRow>
        <PreferenceRow title='Port' description='Not 4000, the debug endpoint’s'>
          <Input
            className='h-8 text-[11px]'
            inputMode='numeric'
            value={port}
            onChange={(event) => setPort(event.target.value.replace(/\D/g, ''))}
            onBlur={() => {
              const value = Number(port)
              if (value > 0 && value < 65536 && value !== 4000 && value !== settings.port) {
                save({ ...settings, port: value })
              } else {
                setPort(String(settings.port))
              }
            }}
          />
        </PreferenceRow>
        <PreferenceRow title='Read-only' description='The agent can look, but not change anything'>
          <Switch
            checked={settings.read_only}
            onCheckedChange={(read_only) => save({ ...settings, read_only })}
          />
        </PreferenceRow>
      </PreferenceSection>
      <PreferenceSection title='Tools'>
        {groups.map(([key, title, description]) => (
          <PreferenceRow key={key} title={title} description={description}>
            <Switch
              checked={settings[key]}
              onCheckedChange={(value) => save({ ...settings, [key]: value })}
            />
          </PreferenceRow>
        ))}
      </PreferenceSection>
      <PreferenceSection
        title='Connect'
        description='Each includes the token. A new token disconnects every agent until it’s pasted again.'
      >
        <PreferenceRow title='Claude Code' description='Run it in a terminal'>
          <Button
            type='button'
            variant='outline'
            size='sm'
            disabled={!status.claude_code}
            onClick={() => status.claude_code && copy('claude', status.claude_code)}
          >
            {copied === 'claude' ? 'Copied' : 'Copy command'}
          </Button>
        </PreferenceRow>
        <PreferenceRow title='LM Studio' description='Add it to mcpServers in mcp.json'>
          <Button
            type='button'
            variant='outline'
            size='sm'
            disabled={!status.lm_studio}
            onClick={() => status.lm_studio && copy('lm', status.lm_studio)}
          >
            {copied === 'lm' ? 'Copied' : 'Copy entry'}
          </Button>
        </PreferenceRow>
        <PreferenceRow title='Token'>
          <Button
            type='button'
            variant='outline'
            size='sm'
            disabled={!status.claude_code}
            onClick={() => {
              void call(commands.newMcpToken)
                .then(setStatus)
                .catch(() => undefined)
            }}
          >
            New token
          </Button>
        </PreferenceRow>
      </PreferenceSection>
    </PreferencePage>
  )
}
