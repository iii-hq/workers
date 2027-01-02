(it, most) => { const text = JSON.stringify(it) ?? 'null'; return new TextEncoder().encode(text).length > most ? null : text }
