# Shape of

Shapeof строит JSON Schema по одному примеру, нескольким строкам JSON Lines или фрагменту объекта JavaScript. На simonenko.su генератор работает в браузере на странице `/tools/json-schema/`. Rust, WebAssembly и Swift используют одно ядро.

## JavaScript и WebAssembly

Установите пакет `@meritt/shapeof-wasm` версии `0.2.0`. Для статического сайта скопируйте из одного пакета `shapeof.js` и `shapeof.wasm`. Сервер статики отдаёт Wasm с типом `application/wasm`. Страница может передать скомпилированный модуль в Worker и использовать его для следующих экземпляров.

```js
import { load } from './shapeof.js';

const module = await WebAssembly.compileStreaming(fetch('./shapeof.wasm'));
const engine = await load(module);
const { schema, notes } = engine.shape('{"price": 1.0000000000000001}', 'plain');

console.log(schema);            // price имеет тип number
console.log(notes.schemaDepth); // 1
```

`load(module)` проверяет версию Wasm. Поле `engine.version` позволяет странице сверить оба файла со своим npm-пином. Синхронный `shape(text, target)` возвращает текст схемы и заметки. При отказе он бросает `Error` со строковым полем `code`.

| Код | Что произошло |
|---|---|
| `syntax` | В `error.at` доступны `reason`, `line`, `column` и `source`. Нумерация с единицы, столбец в кодовых точках Unicode. |
| `depth` | Вложенность документа превысила предел парсера или вложенность результирующей схемы превысила 64 уровня. |
| `too_large` | Длина входа превысила 1 000 000 единиц UTF-16. |
| `too_complex` | Структура, размер отчёта или преобразование числового имени исчерпали бюджет. |
| `invalid_argument` | Тип аргумента или имя профиля недопустимы. |
| `version` | Версии обвязки и Wasm расходятся. |
| `internal` | Вычисление завершилось внутренней ошибкой. После Wasm trap следующий явный вызов использует свежий экземпляр. |

## Профили

`plain` строит схему Draft 2020-12, принимающую исходный строгий JSON-документ или каждую запись строгого JSON Lines. Имена свойств должны декодироваться в символы Unicode. Для непарного суррогата в экранированном имени генератор указывает место ошибки. `openai` и `anthropic` строят схемы для структурированных ответов. В этих профилях один массив объектов служит списком примеров. OpenAI требует все свойства и допускает `null` для отсутствовавших. Anthropic сохраняет такие свойства необязательными.

В `notes` входят `schemaDepth` (вложенность объектов и массивов), `unionNodes` (узлы с объединением типов), `properties`, `optional`, `names` (суммарная длина имён в UTF-16), `empty` (пути к элементам пустых массивов) и `rootObject`.

## Rust

```bash
cargo add shapeof-core@0.2.0
```

```rust
use shapeof_core::{Outcome, Target, infer};

let outcome = infer(r#"{"id": 1, "name": "Ада"}"#, Target::Plain);
if let Outcome::Schema { text, notes } = outcome {
    assert_eq!(notes.properties, 2);
    println!("{text}");
}
```

## Swift

```swift
.package(url: "https://github.com/meritt/shapeof.rs", exact: "0.2.0")
```

```swift
import ShapeOf

let inferred = try ShapeOf.shape(#"{"id": 1, "name": "Ада"}"#, for: .openai)
print(inferred.schema)
```

SwiftPM использует универсальную библиотеку для macOS 27. Принципы вывода, ограничения и устройство пакетов описаны в [архитектуре](docs/architecture.md).

## Автор

[Алексей Симоненко](https://simonenko.xyz)

## Лицензия

MIT. Смотрите файл `LICENSE`.
