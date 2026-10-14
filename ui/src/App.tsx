import { useState, useEffect, useCallback, useRef } from 'react';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Card, CardContent } from '@/components/ui/card';
import { Badge } from '@/components/ui/badge';
import { Dialog, DialogContent, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { Skeleton } from '@/components/ui/skeleton';
import { ContentBody } from '@/components/ContentBody';
import {
  Search, Plus, Sun, Moon, X, ExternalLink, Cloud,
  Star, Heart, FolderPlus, FolderOpen, BookOpen, Pencil, Trash2, Link2, ChevronLeft, ChevronRight,
} from 'lucide-react';

interface Entry {
  id: string;
  title: string;
  source_url: string;
  source_type: string;
  created_at: string;
  snippet: string;
  tags?: string[];
  starred: boolean;
  loved?: boolean;
  author?: string;
  derived_from?: string[];
  confidence?: number;
}

interface Connection {
  from: string;
  to: string;
  kind: string;
  author: string;
  note: string;
  confidence: number;
}

interface Stats { total_entries: number; }

const API = '';
const PER_PAGE = 24;
const SOURCE_TYPES = ['all', 'web', 'x', 'youtube', 'github', 'reddit', 'note', 'starred', 'loved'] as const;
type SourceFilter = (typeof SOURCE_TYPES)[number];
type Theme = 'dark' | 'light';

const SRC_LABELS: Record<string, string> = { x: 'X', youtube: 'YT', github: 'GH', reddit: 'Reddit', web: 'Web', feed: 'Feed', note: 'Note' };

/** The typed connection vocabulary. One list, so the menu and the labels agree. */
const CONNECTION_KINDS: { value: string; label: string }[] = [
  { value: 'references', label: 'references' },
  { value: 'supports', label: 'supports' },
  { value: 'contradicts', label: 'contradicts' },
  { value: 'derived_from', label: 'derived from' },
];

function timeAgo(iso: string) {
  const diff = Date.now() - new Date(iso).getTime();
  const mins = Math.floor(diff / 60000);
  if (mins < 1) return 'now';
  if (mins < 60) return `${mins}m`;
  const h = Math.floor(mins / 60);
  if (h < 24) return `${h}h`;
  return `${Math.floor(h / 24)}d`;
}

/**
 * Make a card snippet safe to inject as HTML. The FTS5 snippet carries <mark>
 * highlight tags we want to keep, but list snippets are otherwise raw stored
 * content — so escape everything first, then restore ONLY the mark tags. Any
 * stored <script>/<img onerror> therefore renders as inert text.
 */
function safeSnippet(snippet: string): string {
  return snippet
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/&lt;mark&gt;/g, '<mark>')
    .replace(/&lt;\/mark&gt;/g, '</mark>');
}

/**
 * Reduce raw stored content (HTML or Markdown) to readable plain text for a
 * card snippet, keeping the FTS <mark> highlights intact. Without this a GitHub
 * README card shows the literal source: `<p align="center"> <img src=...` and
 * `ripgrep (rg) -----------`.
 */
function toPlainText(s: string): string {
  return s
    .replace(/!\[[^\]]*\]\([^)]*\)/g, ' ')
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/<\/?(?!mark\b)[a-zA-Z][^>]*>/g, ' ')
    // A snippet is cut at 200 chars, so it can END mid-tag with no closing '>'.
    .replace(/<[^>]*$/, ' ')
    .replace(/^\s{0,3}#{1,6}\s+/gm, '')
    .replace(/^\s{0,3}[-*+]\s+/gm, '')
    .replace(/^\s{0,3}\d+\.\s+/gm, '')
    .replace(/^\s{0,3}[-=]{2,}\s*$/gm, ' ')
    .replace(/[*_~`|>]+/g, ' ')
    .replace(/&(?:[a-z]+|#\d+);/gi, ' ')
    .replace(/\s+/g, ' ')
    .trim();
}

/** Strip the scheme from a URL so a source link reads compactly. */
function prettyUrl(url: string): string {
  return url.replace(/^https?:\/\//, '').replace(/\/$/, '');
}

export default function App() {
  const [entries, setEntries] = useState<Entry[]>([]);
  const [stats, setStats] = useState<Stats | null>(null);
  const [query, setQuery] = useState('');
  const [loading, setLoading] = useState(true);
  const [page, setPage] = useState(1);
  const [detail, setDetail] = useState<Entry | null>(null);
  const [detailContent, setDetailContent] = useState<string | null>(null);
  const [related, setRelated] = useState<Entry[] | null>(null);
  const [connections, setConnections] = useState<Connection[]>([]);
  const [connectFor, setConnectFor] = useState<string | null>(null);
  const [colOpen, setColOpen] = useState(false);
  const [colFor, setColFor] = useState<string | null>(null);
  const [colName, setColName] = useState('');
  const [collections, setCollections] = useState<{ id: string; name: string; count: number }[]>([]);
  const [editing, setEditing] = useState(false);
  const [editTitle, setEditTitle] = useState('');
  const [editContent, setEditContent] = useState('');
  const [sourceFilter, setSourceFilter] = useState<SourceFilter>('all');
  const [captureOpen, setCaptureOpen] = useState(false);
  const [captureUrl, setCaptureUrl] = useState('');
  const [capturing, setCapturing] = useState(false);
  const [month, setMonth] = useState<string | null>(null);
  const [noteOpen, setNoteOpen] = useState(false);
  const [noteText, setNoteText] = useState('');
  const [noteTitle, setNoteTitle] = useState('');
  const [savingNote, setSavingNote] = useState(false);
  const [syncOpen, setSyncOpen] = useState(false);
  const [syncConfigured, setSyncConfigured] = useState(false);
  const [syncEmail, setSyncEmail] = useState('');
  const [syncServerUrl, setSyncServerUrl] = useState('');
  const [syncPassword, setSyncPassword] = useState('');
  const [syncing, setSyncing] = useState(false);
  const [toast, setToast] = useState<string | null>(null);
  const [theme, setTheme] = useState<Theme>(() => {
    if (typeof window === 'undefined') return 'dark';
    return window.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark';
  });
  const searchRef = useRef<HTMLInputElement>(null);
  const debounceRef = useRef<ReturnType<typeof setTimeout>>(undefined);

  // Theme: apply + listen to system changes
  useEffect(() => {
    document.documentElement.setAttribute('data-theme', theme);
    localStorage.setItem('pliny-theme', theme);
  }, [theme]);

  useEffect(() => {
    const mq = window.matchMedia('(prefers-color-scheme: light)');
    const handler = (e: MediaQueryListEvent) => {
      if (!localStorage.getItem('pliny-theme')) setTheme(e.matches ? 'light' : 'dark');
    };
    mq.addEventListener('change', handler);
    return () => mq.removeEventListener('change', handler);
  }, []);

  const showToast = (msg: string) => { setToast(msg); setTimeout(() => setToast(null), 3000); };

  const fetchEntries = useCallback(async (q = '', pg = 1) => {
    setLoading(true);
    try {
      const p = new URLSearchParams({ q, limit: String(PER_PAGE), page: String(pg) });
      if (month) {
        p.set('from', `${month}-01`);
        const [y, m] = month.split('-').map(Number);
        p.set('to', `${month}-${String(new Date(y, m, 0).getDate()).padStart(2, '0')}`);
      }
      const r = await fetch(`${API}/api/entries?${p}`);
      const d = await r.json();
      setEntries(d.entries || []);
    } catch { /* */ }
    finally { setLoading(false); }
  }, []);

  const fetchStats = useCallback(async () => {
    try { const r = await fetch(`${API}/api/stats`); setStats(await r.json()); } catch { /* */ }
  }, []);

  useEffect(() => { fetchEntries(); fetchStats(); }, [fetchEntries, fetchStats, month]);

  const fmtMonth = (ym: string) => new Date(+ym.split('-')[0], +ym.split('-')[1] - 1)
    .toLocaleString('default', { month: 'long', year: 'numeric' });
  const shiftMonth = (dir: number) => {
    if (!month) return;
    const [y, m] = month.split('-').map(Number);
    const d = new Date(y, m - 1 + dir, 1);
    setMonth(`${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}`);
  };

  // Debounced live search
  const onQueryChange = (value: string) => {
    setQuery(value);
    clearTimeout(debounceRef.current);
    debounceRef.current = setTimeout(() => {
      setPage(1);
      fetchEntries(value, 1);
    }, 300);
  };

  const doSearch = (e: React.FormEvent) => {
    e.preventDefault();
    clearTimeout(debounceRef.current);
    setPage(1);
    fetchEntries(query, 1);
  };

  /** Open the collection picker for an entry (replaces a native prompt). */
  const openCollections = async (entryId: string) => {
    const r = await fetch(`${API}/api/collections`);
    if (!r.ok) return;
    setCollections((await r.json()).collections || []);
    setColName('');
    setColFor(entryId);
    setColOpen(true);
  };

  /** Add an entry to a named collection, creating that collection if it is new. */
  const addToCollection = async (entryId: string, rawName: string) => {
    const name = rawName.trim();
    if (!name) return;
    let col = collections.find(c => c.name.toLowerCase() === name.toLowerCase());
    if (!col) {
      const cr = await fetch(`${API}/api/collections`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ name }),
      });
      if (!cr.ok) { showToast('Error'); return; }
      col = await cr.json();
    }
    const ar = await fetch(`${API}/api/collection/${col!.id}/add`, {
      method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ entry_id: entryId }),
    });
    setColOpen(false);
    showToast(ar.ok ? `Added to ${col!.name}` : 'Error');
  };

  const doToggleStar = async (id: string) => {
    try {
      const r = await fetch(`${API}/api/entry/${id}/star`, { method: 'POST' });
      if (r.ok) {
        const d = await r.json();
        setEntries(prev => prev.map(e => e.id === id ? { ...e, starred: d.starred } : e));
        if (detail?.id === id) setDetail(prev => prev ? { ...prev, starred: d.starred } : null);
      }
    } catch { /* */ }
  };

  const doToggleLove = async (id: string) => {
    try {
      const r = await fetch(`${API}/api/entry/${id}/love`, { method: 'POST' });
      if (r.ok) {
        const d = await r.json();
        setEntries(prev => prev.map(e => e.id === id ? { ...e, loved: d.loved } : e));
        if (detail?.id === id) setDetail(prev => prev ? { ...prev, loved: d.loved } : prev);
      }
    } catch { /* */ }
  };


  const doCapture = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!captureUrl.trim()) return;
    setCapturing(true);
    try {
      const r = await fetch(`${API}/api/ingest/add-url`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ url: captureUrl.trim() }),
      });
      const d = await r.json();
      if (d.status === 'ingested') {
        setCaptureUrl(''); setCaptureOpen(false);
        fetchEntries(query, page); fetchStats();
        showToast('Saved');
      } else if (d.status === 'duplicate') {
        setCaptureUrl(''); setCaptureOpen(false);
        showToast('Already saved');
      } else { showToast('No content found'); }
    } catch { showToast('Error'); }
    finally { setCapturing(false); }
  };

  const doSaveNote = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!noteText.trim()) return;
    setSavingNote(true);
    try {
      const r = await fetch(`${API}/api/notes`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          content: noteText.trim(),
          title: noteTitle.trim() || undefined,
        }),
      });
      const d = await r.json();
      if (d.status === 'created') {
        setNoteText(''); setNoteTitle(''); setNoteOpen(false);
        fetchEntries(query, page); fetchStats();
        showToast('Note saved');
      }
    } catch { showToast('Error'); }
    finally { setSavingNote(false); }
  };

  const openSync = async () => {
    setSyncOpen(true);
    try {
      const r = await fetch(`${API}/api/sync/status`);
      if (r.ok) {
        const d = await r.json();
        setSyncConfigured(!!d.configured);
      }
    } catch { /* */ }
  };

  const doSyncAccount = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!syncEmail.trim() || !syncPassword.trim()) return;
    setSyncing(true);
    try {
      const r = await fetch(`${API}/api/sync/account`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ email: syncEmail.trim(), server_url: syncServerUrl.trim(), password: syncPassword }),
      });
      if (r.ok) { setSyncConfigured(true); setSyncPassword(''); showToast('Sync account connected'); }
      else showToast('Sync account failed');
    } catch { showToast('Error'); }
    finally { setSyncing(false); }
  };

  const doSync = async (action: 'backup' | 'restore') => {
    if (!syncPassword.trim()) { showToast('Enter your password'); return; }
    setSyncing(true);
    try {
      const r = await fetch(`${API}/api/sync/${action}`, {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ password: syncPassword }),
      });
      if (r.ok) { showToast(action === 'backup' ? 'Backed up' : 'Restored'); setSyncPassword(''); fetchEntries(query, page); fetchStats(); }
      else showToast(`${action} failed`);
    } catch { showToast('Error'); }
    finally { setSyncing(false); }
  };

  const openDetail = async (entry: Entry) => {
    setDetail(entry); setDetailContent(null); setRelated(null); setConnections([]);
    try {
      const r = await fetch(`${API}/api/entry/${entry.id}`);
      if (r.ok) {
        const d = await r.json();
        setDetailContent(d.content && d.content.length > 0 ? d.content : entry.snippet);
        // Adopt the fetched entry's own fields. A related-entry stub carries no
        // source_url/source_type, so without this its source link is dead and its
        // body renders in the wrong format.
        setDetail(prev => prev ? {
          ...prev,
          title: d.title ?? prev.title,
          source_url: d.source_url ?? prev.source_url,
          source_type: d.source_type ?? prev.source_type,
          author: d.author ?? prev.author,
          confidence: d.confidence ?? prev.confidence,
          derived_from: d.derived_from ?? prev.derived_from,
        } : prev);
      } else {
        setDetailContent(entry.snippet);
      }
    } catch { setDetailContent(entry.snippet); }
    // Fetch connections
    try {
      const r = await fetch(`${API}/api/entry/${entry.id}/connections`);
      if (r.ok) {
        const d = await r.json();
        if (d.connections) setConnections(d.connections);
      }
    } catch { /* */ }
    // Fetch related entries
    try {
      const r = await fetch(`${API}/api/entry/${entry.id}/related`);
      if (r.ok) {
        const d = await r.json();
        if (d.related && d.related.length > 0) {
          // Fetch titles for related IDs
          const relatedEntries: Entry[] = [];
          for (const rid of d.related.slice(0, 5)) {
            try {
              const rr = await fetch(`${API}/api/entry/${rid}`);
              if (rr.ok) {
                const rd = await rr.json();
                relatedEntries.push({ id: rid, title: rd.title || rid, source_url: rd.source_url || '', source_type: rd.source_type || 'web', created_at: rd.created_at || '', snippet: '', starred: false });
              }
            } catch { /* skip */ }
          }
          setRelated(relatedEntries);
        }
      }
    } catch { /* */ }
  };

  // 'starred' and 'loved' are flags, not source types. Filtering them by
  // source_type matched nothing, which left the starred chip dead.
  const filtered = sourceFilter === 'all'
    ? entries
    : sourceFilter === 'starred'
      ? entries.filter(e => e.starred)
      : sourceFilter === 'loved'
        ? entries.filter(e => e.loved)
        : entries.filter(e => e.source_type === sourceFilter);

  // Keyboard shortcuts
  useEffect(() => {
    const h = (e: KeyboardEvent) => {
      if (e.key === 'Escape') { setDetail(null); setDetailContent(null); setCaptureOpen(false); setNoteOpen(false); }
      if ((e.metaKey || e.ctrlKey) && e.key === 'k') { e.preventDefault(); searchRef.current?.focus(); }
      if (e.key === '/' && document.activeElement !== searchRef.current) {
        e.preventDefault(); searchRef.current?.focus(); searchRef.current?.select();
      }
    };
    window.addEventListener('keydown', h);
    return () => window.removeEventListener('keydown', h);
  }, []);

  return (
    <div className="max-w-3xl mx-auto px-5 py-5 pb-20">
      {/* Header */}
      <header className="flex items-center justify-between pb-3 mb-4 border-b">
        <div className="flex items-baseline gap-3">
          <h1 className="font-mono text-lg font-semibold tracking-tight text-primary">Pliny</h1>
          {stats != null && (
            <span className="text-xs text-muted-foreground tabular-nums">
              {stats.total_entries} {stats.total_entries === 1 ? 'entry' : 'entries'}
            </span>
          )}
        </div>
        <div className="flex gap-2">
          <Button variant="default" size="sm" onClick={() => { setCaptureOpen(!captureOpen); setNoteOpen(false); }}>
            {captureOpen ? <X className="h-3.5 w-3.5" /> : <Plus className="h-3.5 w-3.5" />}
            {captureOpen ? '' : 'Capture'}
          </Button>
          <Button variant="outline" size="sm" onClick={() => { setNoteOpen(!noteOpen); setCaptureOpen(false); }}>
            {noteOpen ? <X className="h-3.5 w-3.5" /> : 'Note'}
          </Button>
          <Button variant="ghost" size="icon" onClick={openSync} title="Backup & sync">
            <Cloud className="h-4 w-4" />
          </Button>
          <Button
            variant="ghost" size="icon"
            onClick={() => {
              localStorage.removeItem('pliny-theme');
              setTheme(t => t === 'dark' ? 'light' : 'dark');
            }}
            title={`Switch to ${theme === 'dark' ? 'light' : 'dark'} mode`}
          >
            {theme === 'dark' ? <Sun className="h-4 w-4" /> : <Moon className="h-4 w-4" />}
          </Button>
        </div>
      </header>

      {/* Capture form */}
      {captureOpen && (
        <form onSubmit={doCapture} className="flex gap-2 mb-4 animate-fade-in">
          <Input
            type="url" value={captureUrl} onChange={e => setCaptureUrl(e.target.value)}
            placeholder="Paste a URL to capture..." autoFocus
          />
          <Button type="submit" disabled={capturing || !captureUrl.trim()} size="sm">
            {capturing ? 'Saving...' : 'Save'}
          </Button>
        </form>
      )}

      {/* Note form */}
      {noteOpen && (
        <form onSubmit={doSaveNote} className="flex flex-col gap-2 mb-4 animate-fade-in">
          <Input
            type="text"
            value={noteTitle}
            onChange={e => setNoteTitle(e.target.value)}
            placeholder="Title (optional)"
            autoFocus
          />
          <textarea
            value={noteText}
            onChange={e => setNoteText(e.target.value)}
            placeholder="Write your note..."
            className="flex min-h-[120px] w-full rounded-md border border-input bg-transparent px-3 py-2 text-sm placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50 resize-y"
          />
          <Button type="submit" disabled={savingNote || !noteText.trim()} size="sm" className="self-end">
            {savingNote ? 'Saving...' : 'Save Note'}
          </Button>
        </form>
      )}

      {/* Search */}
      <form onSubmit={doSearch} className="mb-3">
        <div className="relative">
          <Search className="absolute left-3 top-1/2 -translate-y-1/2 h-4 w-4 text-muted-foreground pointer-events-none" />
          <Input
            ref={searchRef}
            type="text"
            value={query}
            onChange={e => onQueryChange(e.target.value)}
            placeholder="Search your knowledge..."
            className="pl-9 pr-16"
            autoFocus
          />
          <kbd className="absolute right-3 top-1/2 -translate-y-1/2 text-[10px] text-muted-foreground/40 pointer-events-none hidden sm:inline">
            /
          </kbd>
        </div>
      </form>

      {/* Source filters */}
      <div className="flex gap-1.5 mb-5 flex-wrap">
        {SOURCE_TYPES.map(t => (
          <Badge
            key={t}
            variant={sourceFilter === t ? 'default' : 'outline'}
            className="cursor-pointer select-none"
            onClick={() => { setSourceFilter(t); setPage(1); }}
          >
            {t === 'all' ? 'All'
              : t === 'starred' ? <span className="inline-flex items-center gap-1"><Star className="h-3 w-3" />starred</span>
              : t === 'loved' ? <span className="inline-flex items-center gap-1"><Heart className="h-3 w-3" />loved</span>
              : SRC_LABELS[t] || t}
          </Badge>
        ))}
      </div>

      {/* Month browser */}
      <div className="flex items-center justify-center gap-2 mb-5">
        {month ? (
          <>
            <Button variant="ghost" size="icon" className="h-7 w-7" onClick={() => shiftMonth(-1)}><ChevronLeft className="h-4 w-4" /></Button>
            <span className="text-xs font-medium text-muted-foreground tabular-nums min-w-[130px] text-center">
              {fmtMonth(month)}
            </span>
            <Button variant="ghost" size="icon" className="h-7 w-7" onClick={() => shiftMonth(1)}><ChevronRight className="h-4 w-4" /></Button>
            <Button variant="ghost" size="sm" className="text-[10px] text-muted-foreground ml-2"
              onClick={() => setMonth(null)}>All time</Button>
          </>
        ) : (
          <Button variant="ghost" size="sm" className="text-xs text-muted-foreground"
            onClick={() => {
              const now = new Date();
              setMonth(`${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, '0')}`);
            }}>
            <span className="inline-flex items-center gap-1">Browse by month <ChevronRight className="h-3 w-3" /></span>
          </Button>
        )}
      </div>

      {/* Content */}
      {loading ? (
        <div className="flex flex-col gap-2">
          {Array.from({ length: 5 }).map((_, i) => (
            <Skeleton key={i} className="h-[72px] w-full rounded-lg" />
          ))}
        </div>
      ) : filtered.length === 0 ? (
        <div className="text-center py-16 text-muted-foreground">
          <div className="flex justify-center mb-3 opacity-30">
            {query ? <Search className="h-8 w-8" /> : sourceFilter !== 'all' ? <FolderOpen className="h-8 w-8" /> : <BookOpen className="h-8 w-8" />}
          </div>
          <p className="text-sm font-medium mb-1">
            {query
              ? 'Nothing found'
              : sourceFilter !== 'all'
              ? `No ${SRC_LABELS[sourceFilter] || sourceFilter} entries yet`
              : 'Your knowledge base is empty'}
          </p>
          <p className="text-xs max-w-xs mx-auto">
            {query
              ? 'Try broadening your search or clear the filter.'
              : sourceFilter !== 'all'
              ? `Capture a ${SRC_LABELS[sourceFilter]} URL to see it here.`
              : 'Click Capture above, paste a URL, or use the browser extension.'}
          </p>
        </div>
      ) : (
        <>
          <div className="flex flex-col gap-2">
            {filtered.map(entry => (
              <Card
                key={entry.id}
                className="cursor-pointer transition-colors animate-fade-in hover:bg-accent/40"
                onClick={() => openDetail(entry)}
              >
                <CardContent className="p-3 flex gap-3 items-start">
                  <Badge variant="outline" className="h-5 w-5 p-0 flex items-center justify-center shrink-0 mt-0.5 text-[10px] select-none">
                    {SRC_LABELS[entry.source_type]?.substring(0, 1) || 'W'}
                  </Badge>
                  <div className="flex-1 min-w-0">
                    <div className="text-sm font-medium leading-snug truncate mb-1">
                      {entry.title}
                    </div>
                    <div
                      className="text-xs text-muted-foreground leading-relaxed line-clamp-2"
                      dangerouslySetInnerHTML={{ __html: safeSnippet(toPlainText(entry.snippet)) }}
                    />
                    {entry.tags && entry.tags.length > 0 && (
                      <div className="flex gap-1 mt-1.5 flex-wrap">
                        {entry.tags.map(t => (
                          <Badge key={t} variant="secondary" className="text-[10px] px-1.5 py-0">{t}</Badge>
                        ))}
                      </div>
                    )}
                  </div>
                  <div className="shrink-0 flex flex-col items-end gap-1">
                    <div className="flex items-center gap-0.5">
                      <button
                        onClick={(e) => { e.stopPropagation(); doToggleStar(entry.id); }}
                        className={`p-1 rounded-md transition-colors ${entry.starred ? 'text-yellow-400' : 'text-muted-foreground/40 hover:text-muted-foreground hover:bg-accent'}`}
                        title={entry.starred ? 'Unstar' : 'Star'}
                      >
                        <Star className="h-3.5 w-3.5" fill={entry.starred ? 'currentColor' : 'none'} />
                      </button>
                      <button
                        onClick={(e) => { e.stopPropagation(); doToggleLove(entry.id); }}
                        className={`p-1 rounded-md transition-colors ${entry.loved ? 'text-rose-500' : 'text-muted-foreground/40 hover:text-muted-foreground hover:bg-accent'}`}
                        title={entry.loved ? 'Remove love' : 'Love'}
                      >
                        <Heart className="h-3.5 w-3.5" fill={entry.loved ? 'currentColor' : 'none'} />
                      </button>
                      <button
                        onClick={(e) => { e.stopPropagation(); openCollections(entry.id); }}
                        className="p-1 rounded-md text-muted-foreground/40 hover:text-muted-foreground hover:bg-accent transition-colors"
                        title="Add to collection"
                      >
                        <FolderPlus className="h-3.5 w-3.5" />
                      </button>
                    </div>
                    <span className="text-[10px] text-muted-foreground/50 whitespace-nowrap tabular-nums">
                      {timeAgo(entry.created_at)}
                    </span>
                  </div>
                </CardContent>
              </Card>
            ))}
          </div>
          {entries.length >= PER_PAGE && (
            <div className="flex justify-center gap-2 mt-5 pt-4 border-t">
              <Button
                variant="outline" size="sm"
                onClick={() => { const p = Math.max(1, page - 1); setPage(p); fetchEntries(query, p); }}
                disabled={page <= 1}
              >
                Prev
              </Button>
              <span className="text-xs text-muted-foreground flex items-center tabular-nums">
                Page {page}
              </span>
              <Button
                variant="outline" size="sm"
                onClick={() => { const p = page + 1; setPage(p); fetchEntries(query, p); }}
                disabled={entries.length < PER_PAGE}
              >
                Next
              </Button>
            </div>
          )}
        </>
      )}

      {/* Detail dialog */}
      <Dialog open={!!detail} onOpenChange={(open) => { if (!open) { setDetail(null); setDetailContent(null); setRelated(null); setConnectFor(null); } }}>
        <DialogContent className="max-w-[95vw] w-[95vw] h-[90vh] max-h-[90vh] p-0 gap-0 flex flex-col overflow-hidden">
          {detail && (
            <>
              <DialogHeader className="px-6 pt-6 pb-3 pr-14">
                <DialogTitle className="pr-6 text-xl leading-snug">{detail.title}</DialogTitle>
                {detail.source_url && (
                  <a
                    href={detail.source_url}
                    target="_blank"
                    rel="noopener noreferrer"
                    title={detail.source_url}
                    className="mt-1 flex items-center gap-1.5 text-xs hover:underline"
                  >
                    <span className="text-muted-foreground">Source</span>
                    <span className="text-primary truncate">{prettyUrl(detail.source_url)}</span>
                    <ExternalLink className="h-3 w-3 shrink-0 text-primary" />
                  </a>
                )}
              </DialogHeader>
              <div className="flex gap-2 px-6 pb-4 border-b">
                <Button variant="ghost" size="sm"
                  className={`text-xs h-7 px-2 gap-1.5 ${detail.loved ? 'text-rose-500 hover:text-rose-500' : 'text-muted-foreground'}`}
                  onClick={() => doToggleLove(detail.id)}
                  title={detail.loved ? 'Remove love' : 'Love'}>
                  <Heart className="h-3.5 w-3.5" fill={detail.loved ? 'currentColor' : 'none'} />
                  {detail.loved ? 'Loved' : 'Love'}
                </Button>
                <Button variant="ghost" size="sm" className="text-xs h-7 px-2 gap-1.5"
                  onClick={() => { setEditing(true); setEditTitle(detail.title); setEditContent(detailContent || ''); }}>
                  <Pencil className="h-3.5 w-3.5" /> Edit
                </Button>
                <Button variant="ghost" size="sm" className="text-xs h-7 px-2 gap-1.5 text-red-500 hover:text-red-500"
                  onClick={async () => {
                    if (!confirm(`Delete "${detail.title}"?`)) return;
                    try {
                      await fetch(`${API}/api/entry/${detail.id}`, { method: 'DELETE' });
                      setDetail(null); setDetailContent(null); setRelated(null); setConnections([]);
                      fetchEntries(query, page); fetchStats();
                      showToast('Deleted');
                    } catch { showToast('Error'); }
                  }}>
                  <Trash2 className="h-3.5 w-3.5" /> Delete
                </Button>
              </div>
              <div className="flex-1 min-h-0 grid md:grid-cols-[minmax(0,1fr)_340px]">
              <div className="overflow-y-auto px-6 py-5">
              <div className="mx-auto max-w-3xl">
                <div className="flex flex-wrap gap-2 items-center text-xs text-muted-foreground pb-4 border-b">
                  <Badge variant="outline" className="text-[10px]">
                    {SRC_LABELS[detail.source_type] || detail.source_type}
                  </Badge>
                  {detail.author && detail.author.startsWith('agent:') && (
                    <Badge variant="secondary" className="text-[10px] bg-purple-500/15 text-purple-500">
                      AI · {detail.author.slice(6)}
                    </Badge>
                  )}
                  {detail.confidence !== undefined && detail.confidence < 1.0 && (
                    <span title="AI confidence" className="text-[10px] text-muted-foreground/70">
                      {Math.round(detail.confidence * 100)}% conf
                    </span>
                  )}
                  <span>{timeAgo(detail.created_at)}</span>
                </div>
                <div className="py-5 text-sm leading-relaxed text-foreground/80 break-words">
                  {editing ? (
                    <div className="flex flex-col gap-2">
                      <Input value={editTitle} onChange={e => setEditTitle(e.target.value)} placeholder="Title" />
                      <textarea
                        value={editContent}
                        onChange={e => setEditContent(e.target.value)}
                        className="w-full min-h-[200px] bg-transparent border border-input rounded-md p-2 text-sm font-mono"
                        placeholder="Content"
                      />
                      <div className="flex gap-2 justify-end">
                        <Button variant="ghost" size="sm" className="text-xs" onClick={() => setEditing(false)}>Cancel</Button>
                        <Button size="sm" className="text-xs" onClick={async () => {
                          try {
                            await fetch(`${API}/api/entry/${detail.id}`, {
                              method: 'PATCH',
                              headers: { 'Content-Type': 'application/json' },
                              body: JSON.stringify({ title: editTitle, content: editContent }),
                            });
                            setEditing(false);
                            setDetailContent(editContent);
                            setDetail(prev => prev ? { ...prev, title: editTitle } : prev);
                            fetchEntries(query, page);
                            showToast('Saved');
                          } catch { showToast('Error'); }
                        }}>Save</Button>
                      </div>
                    </div>
                  ) : detailContent !== null ? (
                    <ContentBody content={detailContent} sourceType={detail.source_type} />
                  ) : (
                      <div className="flex items-center gap-2 opacity-40">
                        <div className="h-3 w-3 border-2 border-current border-t-transparent rounded-full animate-spin" />
                        Loading content...
                      </div>
                    )}
                </div>
                {detail.source_url && !editing && (
                  <div className="pt-4 border-t">
                    <a
                      href={detail.source_url}
                      target="_blank"
                      rel="noopener noreferrer"
                      className="inline-flex items-center gap-1 text-xs text-primary hover:underline"
                    >
                      Open original source <ExternalLink className="h-3 w-3" />
                    </a>
                  </div>
                )}
              </div>
              </div>
              <aside className="overflow-y-auto border-t md:border-t-0 md:border-l px-6 py-5 bg-muted/20">
              {(detail.derived_from?.length ?? 0) > 0 && (
                <div className="pb-4 mb-4 border-b border-border/60 last:border-b-0 last:pb-0 last:mb-0">
                  <h4 className="text-xs font-medium text-muted-foreground mb-2">Provenance</h4>
                  <div className="flex flex-col gap-1.5">
                    {detail.derived_from!.map((src, i) => (
                      <div key={i} className="flex items-center gap-2 text-xs text-muted-foreground">
                        <span className="text-primary/70">derived from</span>
                        <a href="#" onClick={(e) => { e.preventDefault(); openDetail({ id: src, title: src, source_url: '', source_type: 'note', created_at: '', snippet: '', starred: false }); }} className="hover:text-foreground truncate">{src}</a>
                      </div>
                    ))}
                  </div>
                </div>
              )}
              {connections.length > 0 && (
                <div className="pb-4 mb-4 border-b border-border/60 last:border-b-0 last:pb-0 last:mb-0">
                  <h4 className="text-xs font-medium text-muted-foreground mb-2">Connections</h4>
                  <div className="flex flex-col gap-1.5">
                    {connections.map((c, i) => {
                      const other = c.from === detail.id ? c.to : c.from;
                      const kindLabel: Record<string, string> = {
                        supports: 'supports', contradicts: 'contradicts',
                        references: 'references', derived_from: 'derived from',
                      };
                      return (
                        <div key={i} className="flex items-center gap-2 text-xs text-muted-foreground">
                          <span className="text-primary/70">{kindLabel[c.kind] || c.kind}</span>
                          <a href="#" onClick={(e) => { e.preventDefault(); openDetail({ id: other, title: other, source_url: '', source_type: 'note', created_at: '', snippet: '', starred: false }); }} className="hover:text-foreground truncate">
                            {other}
                          </a>
                          {c.note && <span className="text-muted-foreground/50 truncate">— {c.note}</span>}
                        </div>
                      );
                    })}
                  </div>
                </div>
              )}
              {related && related.length > 0 && (
                <div className="pb-4 mb-4 border-b border-border/60 last:border-b-0 last:pb-0 last:mb-0">
                  <h4 className="text-xs font-medium text-muted-foreground mb-2">Related</h4>
                  <div className="flex flex-col gap-1.5">
                    {related.map(r => (
                      <div key={r.id} className="relative flex items-center gap-2 group">
                        <a
                          href="#"
                          onClick={(e) => { e.preventDefault(); openDetail(r); }}
                          className="text-sm text-muted-foreground hover:text-foreground truncate transition-colors flex-1"
                        >
                          {r.title}
                        </a>
                        <button
                          onClick={(e) => {
                            e.preventDefault(); e.stopPropagation();
                            setConnectFor(connectFor === r.id ? null : r.id);
                          }}
                          className="p-1 rounded-md text-muted-foreground/40 hover:text-primary hover:bg-accent transition-colors"
                          title="Connect this entry to that one"
                        >
                          <Link2 className="h-3.5 w-3.5" />
                        </button>
                        {connectFor === r.id && (
                          <>
                            {/* click anywhere else to dismiss */}
                            <div className="fixed inset-0 z-10" onClick={() => setConnectFor(null)} />
                            <div className="absolute right-0 top-6 z-20 w-36 rounded-md border bg-popover p-1 shadow-md">
                              <p className="px-2 py-1 text-[10px] uppercase tracking-wide text-muted-foreground/60">
                                Connect as
                              </p>
                              {CONNECTION_KINDS.map(k => (
                                <button
                                  key={k.value}
                                  onClick={async () => {
                                    setConnectFor(null);
                                    try {
                                      await fetch(`${API}/api/connections`, {
                                        method: 'POST', headers: { 'Content-Type': 'application/json' },
                                        body: JSON.stringify({ from: detail.id, to: r.id, kind: k.value }),
                                      });
                                      const rr = await fetch(`${API}/api/entry/${detail.id}/connections`);
                                      if (rr.ok) setConnections((await rr.json()).connections || []);
                                      showToast(`Connected: ${k.label}`);
                                    } catch { showToast('Error'); }
                                  }}
                                  className="block w-full rounded px-2 py-1 text-left text-xs hover:bg-accent hover:text-accent-foreground"
                                >
                                  {k.label}
                                </button>
                              ))}
                            </div>
                          </>
                        )}
                      </div>
                    ))}
                  </div>
                </div>
              )}
              {connections.length === 0 && (!related || related.length === 0) && (
                <p className="flex gap-2 text-xs text-muted-foreground/60 leading-relaxed">
                  <Link2 className="h-3.5 w-3.5 shrink-0 mt-0.5" />
                  <span>Nothing linked yet. Open a related entry and connect it — connections and related entries appear here.</span>
                </p>
              )}
              </aside>
              </div>
            </>
          )}
        </DialogContent>
      </Dialog>

      {/* Collection picker — replaces a native prompt() */}
      <Dialog open={colOpen} onOpenChange={setColOpen}>
        <DialogContent className="max-w-md">
          <DialogHeader>
            <DialogTitle className="pr-6">Add to collection</DialogTitle>
          </DialogHeader>
          <form
            className="flex gap-2"
            onSubmit={(e) => { e.preventDefault(); if (colFor) addToCollection(colFor, colName); }}
          >
            <Input
              autoFocus
              value={colName}
              onChange={(e) => setColName(e.target.value)}
              placeholder="New or existing collection"
            />
            <Button type="submit" disabled={!colName.trim()}>Add</Button>
          </form>
          {collections.length > 0 && (
            <div className="mt-1">
              <p className="text-xs text-muted-foreground mb-2">Existing</p>
              <div className="flex flex-wrap gap-2">
                {collections.map(c => (
                  <button
                    key={c.id}
                    onClick={() => { if (colFor) addToCollection(colFor, c.name); }}
                    className="rounded-full border px-3 py-1 text-xs hover:bg-accent hover:text-accent-foreground transition-colors"
                  >
                    {c.name} <span className="text-muted-foreground/60">{c.count}</span>
                  </button>
                ))}
              </div>
            </div>
          )}
        </DialogContent>
      </Dialog>

      {/* Sync / backup dialog */}
      <Dialog open={syncOpen} onOpenChange={(open) => { if (!open) setSyncOpen(false); }}>
        <DialogContent className="max-w-sm">
          <DialogHeader>
            <DialogTitle>Backup &amp; sync</DialogTitle>
          </DialogHeader>
          <div className="space-y-3">
            {!syncConfigured ? (
              <form onSubmit={doSyncAccount} className="flex flex-col gap-2">
                <p className="text-xs text-muted-foreground">
                  Connect to a Pliny sync server to back up your knowledge with
                  zero-knowledge encryption (your data is encrypted before it leaves
                  this device).
                </p>
                <Input type="email" value={syncEmail} onChange={e => setSyncEmail(e.target.value)} placeholder="Email" autoFocus />
                <Input type="url" value={syncServerUrl} onChange={e => setSyncServerUrl(e.target.value)} placeholder="https://sync.pliny.app" />
                <Input type="password" value={syncPassword} onChange={e => setSyncPassword(e.target.value)} placeholder="Password (never stored)" />
                <Button type="submit" disabled={syncing} size="sm" className="self-end">
                  {syncing ? 'Connecting...' : 'Connect'}
                </Button>
              </form>
            ) : (
              <div className="flex flex-col gap-2">
                <p className="text-xs text-muted-foreground">
                  Sync account connected. Enter your password to back up or restore.
                </p>
                <Input type="password" value={syncPassword} onChange={e => setSyncPassword(e.target.value)} placeholder="Password" />
                <div className="flex gap-2 justify-end">
                  <Button variant="outline" size="sm" disabled={syncing} onClick={() => doSync('backup')}>
                    {syncing ? 'Working...' : 'Backup now'}
                  </Button>
                  <Button variant="outline" size="sm" disabled={syncing} onClick={() => doSync('restore')}>
                    Restore
                  </Button>
                </div>
              </div>
            )}
          </div>
        </DialogContent>
      </Dialog>

      {/* Toast */}
      {toast && (
        <div className="fixed bottom-8 left-1/2 -translate-x-1/2 z-[200] bg-card border rounded-lg px-5 py-2 text-sm shadow-lg animate-fade-in select-none">
          {toast}
        </div>
      )}
    </div>
  );
}
