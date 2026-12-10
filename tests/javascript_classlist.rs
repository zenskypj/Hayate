use hayate::js::{Limits, ScriptPage, Value};

#[test]
fn class_list_is_live_ordered_indexed_and_put_forward() {
    let mut page = ScriptPage::parse(
        "<p id=sample class='  old   first old second  '></p>",
        Limits::default(),
    );
    let result = page
        .evaluate(
            r#"
            const element = document.getElementById('sample');
            const list = element.classList;
            const attr = list.value;
            const initially = [list.length, list[1], list.item(99), Object.keys(list).join(',')];
            list.replace('old', 'second');
            list.add('last', 'first', 'last');
            list.toggle('hidden', true);
            let name = '';
            try { list.remove('first', 'invalid token'); } catch (error) { name = error.name; }
            let replacementError = '';
            try { list.replace(' ', ''); } catch (error) { replacementError = error.name; }
            const unchanged = list.contains('first');
            const transformed = element.getAttribute('class');
            element.setAttribute('class', 'alpha beta');
            const iterator = list.values();
            const first = iterator.next().value;
            element.className = 'alpha gamma delta';
            const live = [...iterator].join(' ');
            const entries = [...list.entries()].map(pair => pair.join(':')).join(',');
            element.classList = 'visible  selected';
            element.classList[0] = 'ignored';
            const hadIndex = 0 in list;
            const deletedIndex = delete list[0];
            element.removeAttribute('class');
            list.remove('unmatched');
            list.toggle('fresh');
            element instanceof Element && list instanceof DOMTokenList &&
              element.classList === list && attr === '  old   first old second  ' &&
              initially[0] === 3 && initially[1] === 'first' && initially[2] === null && initially[3] === '0,1,2' &&
              name === 'InvalidCharacterError' && replacementError === 'SyntaxError' && unchanged && transformed === 'second first last hidden' &&
              first === 'alpha' && live === 'gamma delta' && entries === '0:alpha,1:gamma,2:delta' &&
              hadIndex && !deletedIndex && list.toString() === 'fresh' && element.className === 'fresh'
            "#,
        )
        .unwrap();
    assert_eq!(result, Value::Boolean(true));
}
