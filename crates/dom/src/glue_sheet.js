  // ------ CSSOM, as far as insertRule, cssRules and deleteRule (CSSOM §6) ------
  //
  // A sheet is read from its element's text (src/sheet.rs) when first asked for, and
  // lives here, in the heap, as a list of rule records. An edit also goes to Rust,
  // which writes the rules in the printed page in place of the text. A new text
  // makes a new sheet, as in a browser. No stylesheet applies here: nothing asks
  // these rules anything until layout.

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
    r.owner = sheet.owner;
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
  // A style element's sheet is its text's now: its rules are read at once, into
  // one string as a linked sheet's are, a record made per rule asked for.
  function newSheet(owner) {
    const s = sheetRecord(owner);
    s.rules = undefined;
    s.lazy = undefined;
    lazyOf(s);
    return s;
  }
  // Its rule list and media list are made when first asked for: a page with
  // many links that only counts its sheets makes one record a sheet.
  function sheetRecord(owner) {
    const s = make(I_CSSStyleSheet);
    s.owner = owner; s.link = false; s.href = null;
    s.mediaList = undefined; s.list = undefined;
    s.disabled = startsDisabled(owner);
    return s;
  }
  function listOf(s) {
    if (s.list === undefined) {
      const l = make(I_CSSRuleList);
      l.sheet = s;
      l.count = () => (s.rules !== undefined ? s.rules.n : lazyOf(s).n);
      l.item = (i) => (s.rules !== undefined ? s.rules[i].w : lazyRule(s, i).w);
      s.list = indexed(l).w;
    }
    return s.list;
  }
  // A sheet's rules: one string and its fields' offsets, a record made per
  // rule asked for, all of them on an edit (DESIGN.md, "Linked sheets").
  const Int32ArrayCtor = Int32Array;
  const lastIndexOf = String.prototype.lastIndexOf;
  // `\0kind\0n\0text` per rule, then `\0count` (src/sheet.rs): only where
  // each rule starts is kept, 4 bytes a rule.
  function lazyOf(s) {
    if (s.lazy === undefined) {
      const joined = D.call(s.link ? OP_linkSheetRules : OP_styleSheetRules, s.owner.g, s.owner.h);
      const end = apply(lastIndexOf, joined, ['\0']);
      const n = +apply(slice, joined, [end + 1]);
      const starts = new Int32ArrayCtor(n + 1);
      let at = 0;
      for (let i = 0; i < n; i++) {
        starts[i] = at;
        const b = apply(indexOf, joined, ['\0', at + 1]);
        const c = apply(indexOf, joined, ['\0', b + 1]);
        at = apply(indexOf, joined, ['\0', c + 1]);
      }
      starts[n] = end;
      const z = create(null);
      z.joined = joined; z.starts = starts; z.n = n; z.made = create(null);
      s.lazy = z;
    }
    return s.lazy;
  }
  function lazyRule(s, i) {
    const z = lazyOf(s);
    let r = z.made[i];
    if (r === undefined) {
      const j = z.joined, a = z.starts[i];
      const b = apply(indexOf, j, ['\0', a + 1]);
      const c = apply(indexOf, j, ['\0', b + 1]);
      const text = apply(slice, j, [c + 1, z.starts[i + 1]]);
      const prelude = apply(slice, text, [0, +apply(slice, j, [b + 1, c])]);
      r = makeRule(s, +apply(slice, j, [a + 1, b]), prelude, text);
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
      e.sheet = newSheet(e);
      e.sheetGeneration = g;
    }
    return e.sheet.w;
  };
  // HTML §4.2.4: a link's sheet, while it is a style sheet link in the
  // document; one that didn't block the scripts from `load` on (DESIGN.md).
  const linkHref = rdescriptor(protos[I_HTMLLinkElement], 'href').get;
  let lateSheets = false;
  const isSpace = (c) => c === 9 || c === 10 || c === 12 || c === 13 || c === 32;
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
  H.HTMLLinkElement_sheet = (e) => {
    // Rust reads `rel`, `disabled`, `type` and `href` (src/sheet.rs).
    if (!connected(e)) return null;
    const state = D.call(OP_linkSheetState, e.g, e.h);
    if (state === 0 || ((state & 2) === 0 && !lateSheets)) return null;
    if (e.sheet === undefined) {
      const s = sheetRecord(e);
      s.link = true;
      // `link.href` when first asked for, not for every sheet a list makes.
      s.href = undefined;
      s.rules = undefined;
      s.lazy = undefined;
      e.sheet = s;
    }
    return e.sheet.w;
  };
  H.StyleSheet_type = () => 'text/css';
  H.StyleSheet_href = (s) => {
    if (s.href === undefined) s.href = apply(linkHref, s.owner.w, []);
    return s.href;
  };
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
  H.CSSStyleSheet_cssRules = (s) => listOf(s);
  H.CSSStyleSheet_rules = (s) => listOf(s);
  // A sheet its element has replaced still works, and is nothing to the page.
  function current_(s) {
    const e = s.owner;
    if (s.link) return e.sheet === s && connected(e) && D.call(OP_linkSheetState, e.g, e.h) !== 0;
    return e.sheet === s && e.sheetGeneration === generation(e) && connected(e);
  }
  // An edit to a style element's sheet goes to Rust, for the print.
  const printed = (s) => !s.link && current_(s);
  // CSSOM "insert a CSS rule", without what needs a rule's meaning: `@import`
  // comes before other rules, and a statement can't follow a style rule.
  function insertRule(s, text, index) {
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
  // CSSOM §6.4.3: the rule's declarations, made when first asked for, from
  // its text after the selector, `{ … }`: read as an element's `style` is,
  // on an element in no tree, so a change stays with the script (host.rs).
  H.CSSStyleRule_style = (r) => {
    if (r.style === undefined) {
      const t = apply(slice, r.text, [r.prelude.length]);
      const open = apply(indexOf, t, ['{']);
      const close = apply(lastIndexOf, t, ['}']);
      const body = open >= 0 && close > open ? apply(slice, t, [open + 1, close]) : '';
      r.style = wrap(r.owner.g, D.call(OP_ruleStyle, r.owner.g, r.owner.h, body));
    }
    return r.style;
  };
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
      const rules = rulesOf(s);
      let at = 0;
      while (rules[at] !== r) at++;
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

  // ------ MediaList (CSSOM §4.1): the sheet's, from `media` when it was made ------
  const MAX_MEDIA = 65536;
  const trimString = String.prototype.trim;
  function serializeMedia(text) {
    if (text === null || text === '') return '';
    if (text.length > MAX_MEDIA) return 'not all';
    return apply(slice, n.matchMedia(text, 0, 0, 1), [2]);
  }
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
      // The element's `media` now: the list is made when first asked for.
      m.queries = queries(serializeMedia(attrOf(s.owner, 'media')));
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
  // CSSOM §6.1 "add a CSS style sheet": an alternate sheet with a title starts
  // disabled (Chromium 153 says false; the spec wins, COMPAT).
  const startsDisabled = (e) => e.m[I_HTMLLinkElement] === true && !!attrOf(e, 'title') && hasToken(attrOf(e, 'rel'), 'alternate');
