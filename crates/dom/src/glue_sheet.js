  // ------ CSSOM, as far as insertRule, cssRules and deleteRule (CSSOM §6) ------
  //
  // A sheet is read from its element's text (src/sheet.rs) when first asked for, and
  // lives here, in the heap, as a list of rule records. An edit also goes to Rust,
  // which writes the rules in the printed page in place of the text. A new text
  // makes a new sheet, as in a browser. No stylesheet applies here: nothing asks
  // these rules anything until layout.
  //
  // A `<link>`'s sheet is the text the caller gave before the scripts ran
  // (P2-DOM-26, `DomRuntime::give_link_sheets`), held in Rust; its rules are read
  // the first time a script asks for them. An edit to one stays here: the link is
  // printed from what the caller gives the printer.

  const SHEET_OWNERS = 7;

  // An object with indexed properties and nothing else, for what has no handle:
  // the record has `count()` and `item(i)`. WebIDL §3.9, as `exotic`, read only.
  function indexed(s) {
    const h = create(null);
    const lookup = (t, k) => {
      const i = indexKey(k);
      if (i < 0) return undefined;
      const r = stateOf(t);
      return i < r.count() ? r.item(i) : undefined;
    };
    h.get = (t, k, r) => { const v = lookup(t, k); return v !== undefined ? v : rget(t, k, r); };
    h.has = (t, k) => lookup(t, k) !== undefined || rhas(t, k);
    h.getOwnPropertyDescriptor = (t, k) => {
      const v = lookup(t, k);
      if (v === undefined) return rdescriptor(t, k);
      const d = create(null);
      d.value = v; d.configurable = true; d.enumerable = true; d.writable = false;
      return d;
    };
    h.set = (t, k, v, r) => (indexKey(k) >= 0 ? false : rset(t, k, v, r));
    h.defineProperty = (t, k, d) => (indexKey(k) >= 0 ? false : rdefine(t, k, d));
    h.deleteProperty = (t, k) => (lookup(t, k) !== undefined ? false : rdelete(t, k));
    h.ownKeys = (t) => {
      const keys = create(null);
      const r = stateOf(t);
      let m = 0;
      const c = r.count();
      for (let i = 0; i < c; i++) keys[m++] = `${i}`;
      const own_ = rownKeys(t);
      for (let i = 0; i < own_.length; i++) keys[m++] = own_[i];
      keys.length = m;
      return keys;
    };
    s.w = new Brand(new ProxyCtor(s.w, h), s);
    return s;
  }
  defineProperty(protos[I_CSSRuleList], symbolIterator, { value: arrayValues, writable: true, configurable: true });
  defineProperty(protos[I_StyleSheetList], symbolIterator, { value: arrayValues, writable: true, configurable: true });

  defineProperty(protos[I_MediaList], symbolIterator, { value: arrayValues, writable: true, configurable: true });

  for (const id of [I_CSSRuleList, I_StyleSheetList, I_MediaList]) {
    op(id, 'item', function item(index) {
      const l = self(this, id);
      need(arguments.length, 1, 'item');
      const i = index >>> 0;
      return i < l.count() ? l.item(i) : null;
    });
  }

  function makeRule(sheet, kind, prelude, text) {
    const r = make(kind === 1 ? I_CSSStyleRule : I_CSSRule);
    r.kind = kind; r.prelude = prelude; r.text = text; r.sheet = sheet;
    return r;
  }
  // Fields, each after a NUL, three to a rule.
  function eachRule(joined, each) {
    let at = 1;
    while (at < joined.length) {
      const a = apply(indexOf, joined, ['\0', at]);
      const b = apply(indexOf, joined, ['\0', a + 1]);
      let end = apply(indexOf, joined, ['\0', b + 1]);
      if (end < 0) end = joined.length;
      each(+apply(slice, joined, [at, a]), apply(slice, joined, [a + 1, b]),
        apply(slice, joined, [b + 1, end]));
      at = end + 1;
    }
  }
  function newSheet(owner, text) {
    const s = sheetRecord(owner);
    s.rules = list();
    eachRule(n.cssRules(text), (kind, prelude, rule) => {
      add(s.rules, makeRule(s, kind, prelude, rule));
    });
    return s;
  }
  // What every sheet has; `rules` is filled by the caller, or by `rulesOf`.
  function sheetRecord(owner) {
    const s = make(I_CSSStyleSheet);
    s.owner = owner; s.link = false; s.crossOrigin = false; s.href = null;
    s.mediaText = serializeMedia(attrOf(owner, 'media'));
    s.mediaList = undefined;
    s.disabled = startsDisabled(owner);
    const l = make(I_CSSRuleList);
    l.sheet = s;
    l.count = () => (s.rules !== undefined ? s.rules.n : lazyOf(s).n);
    l.item = (i) => (s.rules !== undefined ? s.rules[i].w : lazyRule(s, i).w);
    s.list = indexed(l).w;
    return s;
  }
  // A linked sheet's rules, read when first needed: a page that only looks
  // at `link.sheet` pays nothing for a large sheet. Read, they stay one
  // string with the offsets of its fields (`lazyOf`), and a rule's record is
  // made when a script asks for that rule, so reading a sheet of a few MB
  // costs about twice its size, not a few hundred bytes a rule. An edit makes
  // them all records (`rulesOf`), keeping those already made.
  const Int32ArrayCtor = Int32Array;
  function lazyOf(s) {
    if (s.lazy === undefined) {
      const joined = D.call(OP_linkSheetRules, s.owner.g, s.owner.h);
      let fields = 0;
      for (let at = apply(indexOf, joined, ['\0', 0]); at >= 0; at = apply(indexOf, joined, ['\0', at + 1])) fields++;
      const n = (fields / 3) | 0;
      const ends = new Int32ArrayCtor(3 * n + 1);
      let i = 0;
      for (let at = apply(indexOf, joined, ['\0', 0]); at >= 0 && i < 3 * n; at = apply(indexOf, joined, ['\0', at + 1])) ends[i++] = at;
      ends[3 * n] = joined.length;
      const z = create(null);
      z.joined = joined; z.ends = ends; z.n = n; z.made = create(null);
      s.lazy = z;
    }
    return s.lazy;
  }
  function lazyRule(s, i) {
    const z = lazyOf(s);
    let r = z.made[i];
    if (r === undefined) {
      const e = z.ends;
      const field = (k) => apply(slice, z.joined, [e[3 * i + k] + 1, e[3 * i + k + 1]]);
      r = makeRule(s, +field(0), field(1), field(2));
      z.made[i] = r;
    }
    return r;
  }
  function rulesOf(s) {
    if (s.rules === undefined) {
      const z = lazyOf(s);
      const rules = list();
      for (let i = 0; i < z.n; i++) add(rules, lazyRule(s, i));
      s.rules = rules;
      s.lazy = null;
    }
    return s.rules;
  }
  // CSSOM §6.1.1: a sheet whose origin-clean flag is unset keeps its rules
  // from scripts. Chromium 153 throws for another origin's sheet without
  // CORS (`cross-origin`), read or written.
  function clean(s) {
    if (s.crossOrigin) throwDom('SecurityError', 'Cannot access rules');
  }
  // HTML §4.2.6: a `type` of anything but CSS has no sheet.
  function cssType(e) {
    const t = attrOf(e, 'type');
    return t === null || t === '' || asciiLower(t) === 'text/css';
  }
  // A sheet is its element's until the text next changes, even back to the same
  // text, and only while the element is in a tree: Rust counts the changes.
  const generation = (e) => D.call(OP_sheetGeneration, e.g, e.h);
  H.HTMLStyleElement_sheet = (e) => {
    if (!connected(e) || !cssType(e)) return null;
    const g = generation(e);
    if (e.sheet === undefined || e.sheetGeneration !== g) {
      e.sheet = newSheet(e, D.call(OP_sheetText, e.g, e.h));
      e.sheetGeneration = g;
    }
    return e.sheet.w;
  };
  // HTML §4.2.4: a link has a sheet while it is in the document as a style
  // sheet link: `rel` has `stylesheet`, no `disabled`, a CSS `type` and an
  // `href` (Chromium 153: `rel-change`, `disabled-attr`, `empty-href` give
  // null), and the caller gave it one before the scripts ran. One that didn't
  // block the parser's scripts (`alternate`, or a `media` the window doesn't
  // match) loads while the page does: null until the document is complete,
  // as Chromium 153 has it at the parser's scripts and `DOMContentLoaded`,
  // and a sheet at `load`.
  const linkHref = rdescriptor(protos[I_HTMLLinkElement], 'href').get;
  let lateSheets = false;
  function linkLoads(e) {
    const rel = attrOf(e, 'rel');
    if (rel === null || !hasToken(rel, 'stylesheet')) return false;
    if (attrOf(e, 'disabled') !== null || !cssType(e)) return false;
    const href = attrOf(e, 'href');
    return href !== null && !isSpaces(href);
  }
  const isSpace = (c) => c === 9 || c === 10 || c === 12 || c === 13 || c === 32;
  // Whether `value`, split at ASCII whitespace, has `token`, ASCII case-insensitively.
  function hasToken(value, token) {
    const v = asciiLower(value);
    let from = 0;
    for (let i = 0; i <= v.length; i++) {
      if (i === v.length || isSpace(apply(charCodeAt, v, [i]))) {
        if (i - from === token.length && apply(slice, v, [from, i]) === token) return true;
        from = i + 1;
      }
    }
    return false;
  }
  function isSpaces(v) {
    for (let i = 0; i < v.length; i++) if (!isSpace(apply(charCodeAt, v, [i]))) return false;
    return true;
  }
  H.HTMLLinkElement_sheet = (e) => {
    if (!connected(e) || !linkLoads(e)) return null;
    const state = D.call(OP_linkSheetState, e.g, e.h);
    if (state === 0 || ((state & 2) === 0 && !lateSheets)) return null;
    if (e.sheet === undefined) {
      const s = sheetRecord(e);
      s.link = true;
      s.crossOrigin = (state & 4) !== 0;
      s.href = apply(linkHref, e.w, []);
      s.rules = undefined;
      s.lazy = undefined;
      e.sheet = s;
    }
    return e.sheet.w;
  };
  H.StyleSheet_type = () => 'text/css';
  H.StyleSheet_href = (s) => s.href;
  H.StyleSheet_ownerNode = (s) => (current_(s) ? s.owner.w : null);
  H.StyleSheet_media = (s) => mediaOf(s);
  H.StyleSheet_disabled = (s) => s.disabled;
  H.set_StyleSheet_disabled = (s, v) => { s.disabled = v; };
  H.StyleSheet_parentStyleSheet = () => null;
  H.StyleSheet_title = (s) => {
    const v = attrOf(s.owner, 'title');
    return v === null || v === '' ? null : v;
  };
  H.CSSStyleSheet_ownerRule = () => null;
  H.CSSStyleSheet_cssRules = (s) => { clean(s); return s.list; };
  H.CSSStyleSheet_rules = (s) => { clean(s); return s.list; };
  // A sheet its element has replaced still works, and is nothing to the page.
  function current_(s) {
    const e = s.owner;
    if (s.link) return e.sheet === s && connected(e) && linkLoads(e);
    return e.sheet === s && e.sheetGeneration === generation(e) && connected(e);
  }
  // Whether an edit goes to Rust, for the printed page: a style element's.
  const printed = (s) => !s.link && current_(s);
  // CSSOM "insert a CSS rule", without what needs a rule's meaning: `@import`
  // comes before other rules, and a statement can't follow a style rule.
  function insertRule(s, text, index) {
    clean(s);
    const rules = rulesOf(s);
    const fields = n.cssRule(text);
    if (index > rules.n) indexError('the index');
    if (fields === undefined) throwDom('SyntaxError', 'the rule can\'t be parsed');
    eachRule(fields, (kind, prelude, rule) => {
      if (kind === 3) {
        for (let i = 0; i < index; i++) {
          if (rules[i].kind !== 3) hierarchy('an @import comes before other rules');
        }
      } else {
        if (kind === 10) {
          for (let i = 0; i < rules.n; i++) {
            if (rules[i].kind !== 3 && rules[i].kind !== 10) {
              throwDom('InvalidStateError', 'a sheet with rules takes no @namespace');
            }
          }
        }
        for (let i = index; i < rules.n; i++) {
          if (rules[i].kind === 3) hierarchy('an @import comes before other rules');
        }
      }
      if (printed(s)) D.call(OP_sheetInsert, s.owner.g, s.owner.h, index, rule);
      for (let i = rules.n; i > index; i--) rules[i] = rules[i - 1];
      rules[index] = makeRule(s, kind, prelude, rule);
      rules.n++;
    });
    return index;
  }
  function deleteRule(s, index) {
    clean(s);
    const rules = rulesOf(s);
    if (index >= rules.n) indexError('the index');
    if (printed(s)) D.call(OP_sheetDelete, s.owner.g, s.owner.h, index);
    rules[index].sheet = null;
    for (let i = index + 1; i < rules.n; i++) rules[i - 1] = rules[i];
    delete rules[--rules.n];
  }
  H.CSSStyleSheet_insertRule = insertRule;
  H.CSSStyleSheet_deleteRule = deleteRule;
  H.CSSStyleSheet_removeRule = deleteRule;
  H.CSSStyleSheet_addRule = (s, selector, style, index) => {
    clean(s);
    const at = index === undefined ? rulesOf(s).n : index;
    insertRule(s, `${selector} { ${style} }`, at);
    return -1;
  };
  H.CSSRuleList_length = (l) => l.count();
  H.StyleSheetList_length = (l) => l.count();
  H.CSSRule_cssText = (r) => r.text;
  H.set_CSSRule_cssText = () => {};
  H.CSSRule_parentRule = () => null;
  H.CSSRule_parentStyleSheet = (r) => (r.sheet === null ? null : r.sheet.w);
  H.CSSRule_type = (r) => r.kind;
  H.CSSStyleRule_selectorText = (r) => r.prelude;
  // Only a selector with no rule's shape changes nothing: as for `insertRule`, what
  // the selector means isn't judged.
  H.set_CSSStyleRule_selectorText = (r, v) => {
    const s = r.sheet;
    if (s === null) return;
    const body = apply(slice, r.text, [r.prelude.length]);
    const fields = n.cssRule(`${v}${body}`);
    if (fields === undefined) return;
    eachRule(fields, (kind, prelude, rule) => {
      if (kind !== 1) return;
      let at = 0;
      while (s.rules[at] !== r) at++;
      if (printed(s)) {
        D.call(OP_sheetDelete, s.owner.g, s.owner.h, at);
        D.call(OP_sheetInsert, s.owner.g, s.owner.h, at, rule);
      }
      r.prelude = prelude; r.text = rule;
    });
  };
  H.Document_styleSheets = (d) => {
    if (d.styleSheets === undefined) {
      const l = make(I_StyleSheetList);
      // CSSOM §6.2: the sheets of the document's HTML `style` and `link`
      // elements, in tree order.
      const elements = htmlList(d, SHEET_OWNERS);
      let known, knownAt = -1, knownLate = false;
      const sheets = () => {
        const at_ = D.call(OP_sheetsVersion, d.g, d.h);
        if (at_ === knownAt && knownLate === lateSheets) return known;
        const out = list();
        const m = size(elements);
        for (let i = 0; i < m; i++) {
          const e = stateOf(at(elements, i));
          let sheet = null;
          if (e.m[I_HTMLStyleElement] === true) sheet = H.HTMLStyleElement_sheet(e);
          else if (e.m[I_HTMLLinkElement] === true) sheet = H.HTMLLinkElement_sheet(e);
          if (sheet !== null) add(out, sheet);
        }
        known = out; knownAt = at_; knownLate = lateSheets;
        return out;
      };
      l.count = () => sheets().n;
      l.item = (i) => sheets()[i];
      d.styleSheets = indexed(l).w;
    }
    return d.styleSheets;
  };

  // ------ MediaList (CSSOM §4.1) ------
  //
  // A sheet's media, from its element's `media` when the sheet was made,
  // serialized as matchMedia's (media.rs): a list of queries, each kept as its
  // serialization. A change here is the sheet's, not the attribute's
  // (Chromium 153: `media-set`).
  const MAX_MEDIA = 65536;
  const trimString = String.prototype.trim;
  function serializeMedia(text) {
    if (text === null || text === '') return '';
    if (text.length > MAX_MEDIA) return 'not all';
    return apply(slice, n.matchMedia(text, 0, 0, 1), [2]);
  }
  // The queries of a serialized list, split at its commas outside brackets.
  function queries(text) {
    const out = list();
    if (text === '') return out;
    let depth = 0, from = 0;
    for (let i = 0; i <= text.length; i++) {
      const c = i < text.length ? apply(charCodeAt, text, [i]) : 44;
      if (c === 40 || c === 91 || c === 123) depth++;
      else if ((c === 41 || c === 93 || c === 125) && depth > 0) depth--;
      else if (c === 44 && depth === 0) {
        add(out, apply(trimString, apply(slice, text, [from, i]), []));
        from = i + 1;
      }
    }
    return out;
  }
  function mediaOf(s) {
    if (s.mediaList === undefined) {
      const m = make(I_MediaList);
      m.queries = queries(s.mediaText);
      m.count = () => m.queries.n;
      m.item = (i) => m.queries[i];
      s.mediaList = indexed(m);
    }
    return s.mediaList.w;
  }
  function joinQueries(q) {
    let out = '';
    for (let i = 0; i < q.n; i++) out += (i > 0 ? ', ' : '') + q[i];
    return out;
  }
  H.MediaList_mediaText = (m) => joinQueries(m.queries);
  H.set_MediaList_mediaText = (m, v) => { m.queries = queries(serializeMedia(v)); };
  H.MediaList_length = (m) => m.queries.n;
  // CSSOM §4.1: one query, appended unless it is there already.
  H.MediaList_appendMedium = (m, medium) => {
    const q = queries(serializeMedia(medium));
    if (q.n !== 1) return;
    for (let i = 0; i < m.queries.n; i++) if (m.queries[i] === q[0]) return;
    add(m.queries, q[0]);
  };
  H.MediaList_deleteMedium = (m, medium) => {
    const q = queries(serializeMedia(medium));
    if (q.n !== 1) return;
    const kept = list();
    for (let i = 0; i < m.queries.n; i++) if (m.queries[i] !== q[0]) add(kept, m.queries[i]);
    if (kept.n === m.queries.n) throwDom('NotFoundError', 'the medium isn\'t in the list');
    m.queries = kept;
  };

  // CSSOM §6.1 "add a CSS style sheet", for the disabled flag a sheet starts
  // with: one with a title is disabled unless its title names the preferred
  // style sheet set, the title of the first sheet in tree order with a title
  // that isn't an alternate's. (Chromium 153 says false for an alternate
  // sheet and a second set: `later-alternate`, `later-two-titles`. The spec
  // wins for DOM behaviour; logged in COMPAT.)
  function startsDisabled(e) {
    const title = attrOf(e, 'title');
    if (title === null || title === '') return false;
    return preferredSet(e) !== title;
  }
  function alternate(e) {
    if (e.m[I_HTMLLinkElement] !== true) return false;
    const rel = attrOf(e, 'rel');
    return rel !== null && hasToken(rel, 'alternate');
  }
  function preferredSet(e) {
    const owners = htmlList(documentOf(e), SHEET_OWNERS);
    const m = size(owners);
    for (let i = 0; i < m; i++) {
      const o = stateOf(at(owners, i));
      const title = attrOf(o, 'title');
      if (title !== null && title !== '' && !alternate(o)) return title;
    }
    return '';
  }
