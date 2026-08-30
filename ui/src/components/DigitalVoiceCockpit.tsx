// ⚠️ THIS FILE IS ON THE MIGRATED LIST (i18n/hardcoded-strings.test.ts).
// QSO One-style software digital-voice client: pick a network, search the
// directory, connect, PTT. No hotspot, no radio. Mode names (DMR, YSF, D-Star,
// EchoLink) are invariant tokens.
import { useEffect, useMemo, useState } from 'react'
import { t } from '../i18n'
import { dvCatalog, dvConnect, dvDisconnect, dvLevels, dvPtt, haltTx } from '../api'
import { LevelMeter } from './LevelMeter'
import { withErrorToast } from '../toast'
import type { AppSnapshot, DvDestination, DvKind, Settings } from '../types'

const KIND_LABEL: Record<DvKind, string> = {
  dmr: 'DMR',
  ysf: 'YSF',
  dstar: 'D-Star',
  echolink: 'EchoLink',
}

interface Props {
  kind: DvKind
  snap: AppSnapshot
  settings: Settings | null
  onSnap: (s: AppSnapshot) => void
  onOpenSettings?: (target: string) => void
  active: boolean
}

export function DigitalVoiceCockpit({ kind, snap, settings, onSnap, onOpenSettings, active }: Props) {
  const [catalog, setCatalog] = useState<DvDestination[]>([])
  const [query, setQuery] = useState('')
  const [picked, setPicked] = useState<string>('')
  const [levels, setLevels] = useState({ tx: 0, rx: 0, udpRx: 0 })
  const [busy, setBusy] = useState(false)
  const dv = snap.dv
  const linked = dv?.link === 'linked'
  const ptt = dv?.ptt === true

  useEffect(() => {
    let live = true
    dvCatalog(kind)
      .then((rows) => {
        if (!live) return
        setCatalog(rows)
        setPicked((p) => p || rows[0]?.id || '')
      })
      .catch(() => {})
    return () => {
      live = false
    }
  }, [kind])

  useEffect(() => {
    if (!linked) {
      setLevels({ tx: 0, rx: 0, udpRx: 0 })
      return
    }
    let live = true
    const tick = () => {
      void dvLevels()
        .then((m) => {
          if (live) setLevels({ tx: m.tx, rx: m.rx, udpRx: m.udpRx ?? 0 })
        })
        .catch(() => {
          if (live) setLevels({ tx: 0, rx: 0, udpRx: 0 })
        })
    }
    tick()
    const id = window.setInterval(tick, 100)
    return () => {
      live = false
      window.clearInterval(id)
    }
  }, [linked])

  const shown = useMemo(() => {
    const q = query.trim().toLowerCase()
    if (!q) return catalog
    return catalog.filter(
      (d) =>
        d.id.toLowerCase().includes(q) ||
        d.name.toLowerCase().includes(q) ||
        d.network.toLowerCase().includes(q),
    )
  }, [catalog, query])

  useEffect(() => {
    if (!active) return
    const isField = (el: EventTarget | null) =>
      el instanceof HTMLElement && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA')
    const down = (e: KeyboardEvent) => {
      if (e.code === 'Space' && !e.repeat && !isField(e.target)) {
        e.preventDefault()
        void withErrorToast(() => dvPtt(true), t('dv.ptt.failed')).then((s) => s && onSnap(s))
      }
    }
    const up = (e: KeyboardEvent) => {
      if (e.code === 'Space' && !isField(e.target)) {
        e.preventDefault()
        void dvPtt(false).then(onSnap).catch(() => {})
      }
    }
    window.addEventListener('keydown', down)
    window.addEventListener('keyup', up)
    return () => {
      window.removeEventListener('keydown', down)
      window.removeEventListener('keyup', up)
      void dvPtt(false).then(onSnap).catch(() => {})
    }
  }, [active, onSnap])

  const startConnect = (id: string) => {
    if (!id || busy) return
    setBusy(true)
    void withErrorToast(() => dvConnect(kind, id), t('dv.connect.failed'))
      .then((s) => s && onSnap(s))
      .finally(() => setBusy(false))
  }
  const connect = () => {
    const id = picked || shown[0]?.id
    if (!id) return
    startConnect(id)
  }
  const disconnect = () => {
    void dvDisconnect().then(onSnap).catch(() => {})
  }
  const key = (on: boolean) => {
    void withErrorToast(() => dvPtt(on), t('dv.ptt.failed')).then((s) => s && onSnap(s))
  }
  const stop = () => {
    void haltTx().then(onSnap).catch(() => {})
  }

  const missing =
    kind === 'dmr' && !(settings?.dvDmrId && settings.dvDmrId > 0)
      ? t('dv.need.dmrId')
      : kind === 'echolink' && !settings?.dvEcholinkPassword
        ? t('dv.need.echolink')
        : null

  return (
    <main className="layout single dv-cockpit">
      <header className="dv-head">
        <h1>{KIND_LABEL[kind]}</h1>
        <span className={`dv-link ${linked ? 'linked' : busy ? 'connecting' : (dv?.link ?? 'idle')}`}>
          {linked
            ? t('dv.link.linked', { dest: dv.dest?.name ?? dv.dest?.id ?? '' })
            : busy
              ? t('dv.link.connecting')
              : t('dv.link.idle')}
        </span>
        {onOpenSettings && (
          <button type="button" className="dv-settings" onClick={() => onOpenSettings('voice-audio')}>
            {t('dv.settings')}
          </button>
        )}
      </header>
      <p className="dv-audio" title={t('dv.audio.hint')}>
        <span>{t('dv.audio.in', { device: settings?.dvAudioIn?.trim() || t('settings.audio.device.systemDefault') })}</span>
        <span>{t('dv.audio.out', { device: settings?.dvAudioOut?.trim() || t('settings.audio.device.systemDefault') })}</span>
      </p>
      {missing && (
        <p className="dv-need">
          {missing}{' '}
          {onOpenSettings && (
            <button type="button" className="dv-settings" onClick={() => onOpenSettings('digital-voice')}>
              {t('dv.settings')}
            </button>
          )}
        </p>
      )}
      <div className="dv-body">
        <aside className="dv-dir">
          <input
            type="search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t('dv.search.placeholder')}
            aria-label={t('dv.search.label')}
          />
          <ul className="dv-list">
            {shown.map((d) => (
              <li key={`${d.network}-${d.id}`}>
                <button
                  type="button"
                  className={`dv-dest${picked === d.id ? ' active' : ''}`}
                  onClick={() => setPicked(d.id)}
                  onDoubleClick={() => {
                    setPicked(d.id)
                    startConnect(d.id)
                  }}
                >
                  <strong>{d.name}</strong>
                  <span>
                    {d.id} · {d.network}
                  </span>
                </button>
              </li>
            ))}
          </ul>
        </aside>
        <section className="dv-session">
          <p className="dv-note">
            {busy ? t('dv.note.connecting') : dv?.note || t('dv.note.idle')}
          </p>
          <div className="dv-levels" role="group" aria-label={t('dv.meter.aria')}>
            <div className="dv-level" title={t('dv.meter.rx.title')}>
              <span>{t('dv.meter.rx')}</span>
              <LevelMeter value={levels.rx} label={t('dv.meter.rx')} variant="compact" />
            </div>
            <div className="dv-level" title={t('dv.meter.tx.title')}>
              <span>{t('dv.meter.tx')}</span>
              <LevelMeter value={levels.tx} label={t('dv.meter.tx')} variant="compact" />
            </div>
          </div>
          {linked && (
            <p className="dv-udp" title={t('dv.meter.udp', { n: String(levels.udpRx ?? 0) })}>
              {t('dv.meter.udp', { n: String(levels.udpRx ?? 0) })}
            </p>
          )}
          <div className="dv-heard">
            <h2>{t('dv.heard.title')}</h2>
            {(dv?.heard ?? []).length === 0 ? (
              <p className="dv-empty">{t('dv.heard.empty')}</p>
            ) : (
              <ul>
                {(dv?.heard ?? []).map((h) => (
                  <li key={`${h.call}-${h.whenUnix}`}>
                    {h.call} · {h.dest}
                  </li>
                ))}
              </ul>
            )}
          </div>
        </section>
      </div>
      <div className="cockpit-txdock dv-dock">
        {linked ? (
          <button type="button" className="od-chip" onClick={disconnect}>
            {t('dv.disconnect')}
          </button>
        ) : (
          <button type="button" className="od-chip" onClick={connect} disabled={!!missing || !picked || busy}>
            {t('dv.connect')}
          </button>
        )}
        <button
          type="button"
          className={`dv-ptt${ptt ? ' keyed' : ''}`}
          disabled={!linked}
          onMouseDown={() => key(true)}
          onMouseUp={() => key(false)}
          onMouseLeave={() => ptt && key(false)}
        >
          {ptt ? t('dv.ptt.keyed') : t('dv.ptt')}
        </button>
        <button type="button" className="dv-stop" onClick={stop}>
          {t('dv.stop')}
        </button>
      </div>
    </main>
  )
}
