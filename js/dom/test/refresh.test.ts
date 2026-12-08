import assert from 'node:assert/strict'
import { test } from 'node:test'
import { createWeb, type Web } from './harness.ts'

/** a page whose head holds the given meta tags, loaded with every navigation recorded */
async function refreshing(head: string, body = ''): Promise<Web & { navigated: [string, string][] }> {
  const web = createWeb({ url: 'http://acde.local/starting/' })
  const navigated: [string, string][] = []
  web.internals.env.navigate = (url, target) => void navigated.push([url, target])
  await web.internals.loadPage(`<!doctype html><html><head><title>starting</title>${head}</head><body>${body}</body></html>`)
  return Object.assign(web, { navigated })
}

test('a meta refresh of 0 seconds with no URL loads the same page again once it has loaded', async () => {
  using web = await refreshing('<meta http-equiv="refresh" content="0">')
  await web.wait(20)
  assert.deepEqual(web.navigated, [['http://acde.local/starting/', '_self']])
})

test('a meta refresh of N seconds goes to its url= only after N seconds', async () => {
  using web = await refreshing(`<meta http-equiv="Refresh" content="1; URL='/ready/'">`)
  await web.wait(500)
  assert.deepEqual(web.navigated, [], 'not before its time')
  await web.wait(700)
  assert.deepEqual(web.navigated, [['http://acde.local/ready/', '_self']])
})

test('the content is read as the HTML standard reads it', async () => {
  const cases: [string, string | null][] = [
    ['0, url = /comma/', 'http://acde.local/comma/'],
    ['0;url="/quoted/"; trailing', 'http://acde.local/quoted/'],
    ['0.9 ; /bare/', 'http://acde.local/bare/'],
    ['.5;url=/dot/', 'http://acde.local/dot/'],
    ['  0  ', 'http://acde.local/starting/'],
    ['0;urlx=/odd/', 'http://acde.local/starting/urlx=/odd/'],
    ['abc', null],
    ['0x;url=/bad/', null],
    ['', null],
  ]
  for (const [content, expected] of cases) {
    using web = await refreshing(`<meta http-equiv="refresh" content="${content.replace(/"/g, '&quot;')}">`)
    await web.wait(20)
    assert.deepEqual(web.navigated, expected === null ? [] : [[expected, '_self']], `content ${JSON.stringify(content)}`)
  }
})

test('only the first meta refresh of a document counts', async () => {
  using web = await refreshing('<meta http-equiv="refresh" content="0;url=/first/"><meta http-equiv="refresh" content="0;url=/second/">')
  await web.wait(20)
  assert.deepEqual(web.navigated, [['http://acde.local/first/', '_self']])
})

test('a meta refresh a script puts into the document counts; one never inserted does not', async () => {
  using web = await refreshing('', `<script>
    const loose = document.createElement('meta'); loose.httpEquiv = 'refresh'; loose.content = '0;url=/loose/'
    addEventListener('load', () => setTimeout(() => {
      const meta = document.createElement('meta'); meta.httpEquiv = 'refresh'; meta.content = '0;url=/added/'; document.head.append(meta)
    }, 0))
  </script>`)
  await web.wait(30)
  assert.deepEqual(web.navigated, [['http://acde.local/added/', '_self']])
})

test("a document replaced before its refresh is due does not refresh to the old document's URL", async () => {
  using web = await refreshing('<meta http-equiv="refresh" content="1;url=/stale/">')
  await web.wait(20)
  web.run(`document.open(); document.write('<!doctype html><html><head><title>new</title></head><body>new</body></html>'); document.close()`)
  await web.wait(1200)
  assert.deepEqual(web.navigated, [])
})

test('a meta refresh to a fragment of the same page moves the hash and does not reload', async () => {
  using web = await refreshing('<meta http-equiv="refresh" content="0;url=#part">', '<h2 id="part">part</h2>')
  await web.wait(20)
  assert.deepEqual(web.navigated, [])
  assert.equal(web.run('location.hash'), '#part')
})
