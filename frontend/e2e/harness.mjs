// The app-specific half of the shared phone-width harness (@xinutec/ui-harness).
// Read by both playwright.config.ts and the harness's static server, so there is
// one place to say what this app is and no port to keep in step — the port is
// allocated from `app`.

/** @type {import('@xinutec/ui-harness/config').HarnessSpec} */
export default {
  app: 'recall',
  dist: 'dist/recall-web/browser',
  // verify.sh points the harness at its scratch build (RECALL_E2E_DIST) so the
  // run reuses that one build instead of producing a second.
  distEnv: 'RECALL_E2E_DIST',
  // The layout specs page.route everything; anything unrouted answers `[]`.
  // These few are for the offline spec, which runs a real service worker that
  // page.route cannot see past: one meeting, readable.
  api: {
    '/api/sessions': {
      items: [
        {
          id: 'meeting-20260115-0935',
          title: 'Budget meeting',
          start: '2026-01-15T09:35:50Z',
          end: '2026-01-15T10:05:50Z',
          turnCount: 1,
          speakers: ['Oskar'],
          language: null,
          tags: [{ id: 1, name: 'work', color: '0e8a16' }],
        },
      ],
    },
    '/api/tags': {
      items: [{ id: 1, name: 'work', color: '0e8a16', description: '', sessions: 1 }],
    },
    '/api/speakers': { names: ['Oskar'] },
    '/api/conversations': {
      items: [
        {
          start: '2026-01-15T09:35:50Z',
          end: '2026-01-15T09:36:10Z',
          turnCount: 1,
          speakers: ['Oskar'],
          preview: 'x',
          moments: [
            {
              start: '2026-01-15T09:35:50Z',
              end: '2026-01-15T09:36:10Z',
              primary: {
                id: 1,
                start: '2026-01-15T09:35:50Z',
                end: '2026-01-15T09:36:10Z',
                text: 'The budget for next quarter stays where it is.',
                language: 'en',
                speaker: { kind: 'named', name: 'Oskar' },
                confidence: 0.9,
                model: 'diarized',
                tier: 'diarized',
                hidden: null,
                hiddenAs: null,
                audioUrl: '/api/audio/1',
                source: 'meeting-20260115-0935',
                cluster: 'SPEAKER_00',
                wordsChecked: false,
              },
              alternates: [],
              sources: ['meeting-20260115-0935'],
            },
          ],
        },
      ],
      hasMore: false,
    },
  },
};
