//! 書式付きの読み取り。

use std::{iter::Peekable, str::Chars};

use super::{FileError, FileRead};
use crate::CharCodeFormat;

/// [`FileRead::scanf`]の結果を受け取る変数です。
///
/// 整数の各型、`f32`、`f64`、`char`、`String`が実装します。ほかの型には実装できません。
pub trait ScanfArg: sealed::Arg {}

mod sealed {
    use super::{Conversion, Value};

    pub trait Arg {
        /// この型で`conversion`の結果を受け取れるか。
        fn accepts(&self, conversion: &Conversion) -> bool;
        /// 値を入れる。型の範囲になければ、何もせず`false`を返す。
        fn store(&mut self, value: Value) -> bool;
    }
}

/// 変換指定。
pub enum Conversion {
    /// `%d`、`%u`、`%x`、`%o`、`%i`。基数が`None`なら、接頭辞で決める。
    Integer(Option<u32>),
    /// `%f`、`%e`、`%g`。
    Float,
    /// `%s`。
    Word,
    /// `%c`。
    Chars { count: usize },
    /// `%[…]`。
    Set {
        is_negated: bool,
        ranges: Vec<(char, char)>,
    },
}

/// 読み取った値。
pub enum Value {
    /// `None`は、`i128`にも収まらない値。
    Integer(Option<i128>),
    /// 小数の表記。引数の型に合わせて、1回の丸めで変換する。
    Float(String),
    Text(String),
}

macro_rules! impl_integer {
    ($($type:ty)*) => {$(
        impl ScanfArg for $type {}
        impl sealed::Arg for $type {
            fn accepts(&self, conversion: &Conversion) -> bool {
                matches!(conversion, Conversion::Integer(_))
            }

            fn store(&mut self, value: Value) -> bool {
                let Value::Integer(Some(value)) = value else {
                    return false;
                };
                value.try_into().map(|value| *self = value).is_ok()
            }
        }
    )*};
}

macro_rules! impl_float {
    ($($type:ty)*) => {$(
        impl ScanfArg for $type {}
        impl sealed::Arg for $type {
            fn accepts(&self, conversion: &Conversion) -> bool {
                matches!(conversion, Conversion::Float)
            }

            fn store(&mut self, value: Value) -> bool {
                let Value::Float(value) = value else {
                    return false;
                };
                value.parse().map(|value| *self = value).is_ok()
            }
        }
    )*};
}

impl_integer!(i8 i16 i32 i64 isize u8 u16 u32 u64 usize);
impl_float!(f32 f64);

impl ScanfArg for char {}
impl sealed::Arg for char {
    fn accepts(&self, conversion: &Conversion) -> bool {
        matches!(conversion, Conversion::Chars { count: 1 })
    }

    fn store(&mut self, value: Value) -> bool {
        let Value::Text(text) = value else {
            return false;
        };
        text.chars()
            .next()
            .map(|character| *self = character)
            .is_some()
    }
}

impl ScanfArg for String {}
impl sealed::Arg for String {
    fn accepts(&self, conversion: &Conversion) -> bool {
        matches!(
            conversion,
            Conversion::Word | Conversion::Chars { .. } | Conversion::Set { .. }
        )
    }

    fn store(&mut self, value: Value) -> bool {
        let Value::Text(text) = value else {
            return false;
        };
        *self = text;
        true
    }
}

/// 書式の要素。
enum Item {
    /// 0文字以上の空白。
    Space,
    /// 同じ文字。
    Literal(char),
    /// `%%`。前の空白を読み飛ばす。
    Percent,
    Convert {
        conversion: Conversion,
        width: usize,
        is_assigned: bool,
    },
}

const fn invalid(reason: &'static str) -> FileError {
    FileError::InvalidScanfFormat { reason }
}

fn is_space(character: char) -> bool {
    matches!(character, ' ' | '\n' | '\r' | '\t')
}

fn parse(format: &str) -> Result<Vec<Item>, FileError> {
    let mut items = vec![];
    let mut rest = format.chars().peekable();
    while let Some(character) = rest.next() {
        if is_space(character) {
            items.push(Item::Space);
            continue;
        }
        if character != '%' {
            items.push(Item::Literal(character));
            continue;
        }
        if rest.next_if_eq(&'%').is_some() {
            items.push(Item::Percent);
            continue;
        }

        let is_assigned = rest.next_if_eq(&'*').is_none();
        let mut width = None;
        while let Some(digit) = rest.peek().and_then(|character| character.to_digit(10)) {
            rest.next();
            width = width
                .unwrap_or(0_usize)
                .checked_mul(10)
                .and_then(|width| width.checked_add(digit as usize))
                .map(Some)
                .ok_or(invalid("文字数が大きすぎます"))?;
        }
        if width == Some(0) {
            return Err(invalid("文字数は1以上にしてください"));
        }

        // 大きさは引数の型で決まるため、読み飛ばす。
        if rest.clone().take(3).eq("I64".chars()) {
            rest.nth(2);
        } else {
            while rest
                .next_if(|character| matches!(character, 'l' | 'L' | 'h' | 'H'))
                .is_some()
            {}
        }
        let conversion = match rest.next() {
            Some('d' | 'D' | 'u' | 'U') => Conversion::Integer(Some(10)),
            Some('x' | 'X') => Conversion::Integer(Some(16)),
            Some('o' | 'O') => Conversion::Integer(Some(8)),
            Some('i' | 'I') => Conversion::Integer(None),
            Some('f' | 'F' | 'e' | 'E' | 'g' | 'G') => Conversion::Float,
            Some('s' | 'S') => Conversion::Word,
            Some('c' | 'C') => Conversion::Chars {
                count: width.unwrap_or(1),
            },
            Some('[') => parse_set(&mut rest)?,
            Some(_) => return Err(invalid("対応していない変換指定です")),
            None => return Err(invalid("変換指定が途中で終わっています")),
        };
        items.push(Item::Convert {
            conversion,
            width: width.unwrap_or(usize::MAX),
            is_assigned,
        });
    }
    Ok(items)
}

/// `[`の後から`]`までを読む。
fn parse_set(rest: &mut Peekable<Chars<'_>>) -> Result<Conversion, FileError> {
    let is_negated = rest.next_if_eq(&'^').is_some();
    let mut characters = vec![];
    // 最初の`]`は、終わりではなく文字として扱う。
    characters.extend(rest.next_if_eq(&']'));
    loop {
        match rest.next() {
            Some(']') => break,
            Some(character) => characters.push(character),
            None => return Err(invalid("`[`に対応する`]`がありません")),
        }
    }

    let mut ranges = vec![];
    let mut characters = characters.as_slice();
    loop {
        characters = match *characters {
            [first, '-', last, ref rest @ ..] => {
                ranges.push((first.min(last), first.max(last)));
                rest
            }
            [character, ref rest @ ..] => {
                ranges.push((character, character));
                rest
            }
            [] => break,
        };
    }
    Ok(Conversion::Set { is_negated, ranges })
}

impl FileRead {
    /// 書式に従って読み、`args`に入れた値の数を返します。`FileRead_scanf`に当たります。
    ///
    /// 読めるデータが1つもないまま終端に達したときは`None`を返します。
    /// 書式と一致しないデータがあると、そこで終わります。読み込み位置は、一致しなかった部分の先頭になります。
    ///
    /// ```
    /// # use dxrust_core::FileRead;
    /// let mut file = FileRead::open_mem("slime, 12 1.5");
    /// let (mut name, mut hp, mut speed) = (String::new(), 0, 0.0);
    /// let count = file.scanf("%[^,],%d%f", &mut [&mut name, &mut hp, &mut speed])?;
    /// assert_eq!(count, Some(3));
    /// assert_eq!((name.as_str(), hp, speed), ("slime", 12, 1.5));
    /// # Ok::<(), dxrust_core::FileError>(())
    /// ```
    ///
    /// # 書式
    ///
    /// | 書式 | 読むもの | 引数の型 |
    /// |---|---|---|
    /// | `%d`、`%u` | 10進数の整数 | 整数 |
    /// | `%x` | 16進数の整数。`0x`があってもよい | 整数 |
    /// | `%o` | 8進数の整数 | 整数 |
    /// | `%i` | 整数。`0x`で始まれば16進数、`0`で始まれば8進数、ほかは10進数 | 整数 |
    /// | `%f`、`%e`、`%g` | 小数。`1.5e-3`のような指数も読む | `f32`、`f64` |
    /// | `%s` | 空白までの文字列 | `String` |
    /// | `%c` | 空白も含む1文字。`%5c`では最大で5文字 | `char`(1文字だけ)、`String` |
    /// | `%[a-z]`、`%[^,]` | 指定した文字、または指定した文字以外が続く部分。0文字でもよい | `String` |
    /// | 空白、改行、タブ | 0文字以上の空白、改行、タブ | なし |
    /// | `%%` | `%` | なし |
    /// | ほかの文字 | 同じ文字 | なし |
    ///
    /// `%c`以外の変換は、前にある空白を読み飛ばします。`%5d`のように、読む最大の文字数を指定できます。
    /// `%*d`のように`*`を付けると、読んだ値を捨てます。
    /// `l`、`h`、`I64`は書けますが、大きさは引数の型で決まるため、意味を持ちません。
    ///
    /// # Errors
    ///
    /// - 書式が不正なとき、引数の数や型が書式に合わないときは[`FileError::InvalidScanfFormat`]。
    /// - 整数が引数の型の範囲にないときは[`FileError::IntegerOutOfRange`]。
    /// - ほかは[`FileRead::gets`]と同じです。
    ///
    /// 書式の誤り以外では、`Err`を返したときに、途中までの値が`args`に入っていることがあります。
    pub fn scanf(
        &mut self,
        format: &str,
        args: &mut [&mut dyn ScanfArg],
    ) -> Result<Option<usize>, FileError> {
        let items = parse(format)?;
        let mut conversions = items.iter().filter_map(|item| match item {
            Item::Convert {
                conversion,
                is_assigned: true,
                ..
            } => Some(conversion),
            _ => None,
        });
        for arg in &*args {
            let conversion = conversions
                .next()
                .ok_or(invalid("引数が変換指定より多くあります"))?;
            if !arg.accepts(conversion) {
                return Err(invalid("引数の型が変換指定に合いません"));
            }
        }
        if conversions.next().is_some() {
            return Err(invalid("引数が変換指定より少ないです"));
        }

        let count = self.read_text(|file, char_code| {
            Scanner {
                file,
                char_code,
                rest: usize::MAX,
            }
            .run(&items, args)
        })?;
        Ok(count.flatten())
    }
}

struct Scanner<'a> {
    file: &'a mut FileRead,
    char_code: CharCodeFormat,
    /// 現在の変換で、あと何文字読めるか。
    rest: usize,
}

impl Scanner<'_> {
    fn run(
        &mut self,
        items: &[Item],
        args: &mut [&mut dyn ScanfArg],
    ) -> Result<Option<usize>, FileError> {
        let mut args = args.iter_mut();
        let mut count = 0;
        for item in items {
            self.rest = usize::MAX;
            let is_matched = match item {
                Item::Space => {
                    self.skip_space()?;
                    true
                }
                Item::Literal(character) => self.eat(|c| c == *character)?.is_some(),
                Item::Percent => {
                    self.skip_space()?;
                    self.eat(|c| c == '%')?.is_some()
                }
                Item::Convert {
                    conversion,
                    width,
                    is_assigned,
                } => {
                    if !matches!(conversion, Conversion::Chars { .. }) {
                        self.skip_space()?;
                    }
                    self.rest = *width;
                    let offset = self.file.tell();
                    match self.convert(conversion)? {
                        Some(value) => {
                            if *is_assigned && let Some(arg) = args.next() {
                                if !arg.store(value) {
                                    return Err(FileError::IntegerOutOfRange { offset });
                                }
                                count += 1;
                            }
                            true
                        }
                        None => {
                            self.file.position = offset;
                            false
                        }
                    }
                }
            };
            if !is_matched {
                return Ok((count > 0 || !self.file.eof()).then_some(count));
            }
        }
        Ok(Some(count))
    }

    fn convert(&mut self, conversion: &Conversion) -> Result<Option<Value>, FileError> {
        // 終端では、0文字でもよい`%[…]`も一致しない。
        if self.file.eof() {
            return Ok(None);
        }
        Ok(match conversion {
            Conversion::Integer(radix) => self.integer(*radix)?.map(Value::Integer),
            Conversion::Float => self.float()?.map(Value::Float),
            Conversion::Word => Some(Value::Text(self.take_while(|c| !is_space(c))?)),
            Conversion::Chars { count } => {
                self.rest = *count;
                Some(Value::Text(self.take_while(|_| true)?))
            }
            Conversion::Set { is_negated, ranges } => Some(Value::Text(self.take_while(|c| {
                let is_included = ranges.iter().any(|&(first, last)| first <= c && c <= last);
                is_included != *is_negated
            })?)),
        })
    }

    /// 整数を読む。整数がなければ`None`、`i128`に収まらなければ`Some(None)`を返す。
    fn integer(&mut self, radix: Option<u32>) -> Result<Option<Option<i128>>, FileError> {
        let is_negative = self.eat(|c| matches!(c, '+' | '-'))? == Some('-');
        let mut radix = radix;
        if matches!(radix, None | Some(16)) {
            let start = (self.file.position, self.rest);
            let is_zero = self.eat(|c| c == '0')?.is_some();
            // `0x`の後に数字がなければ、`0`だけを読む。
            if is_zero
                && self.eat(|c| matches!(c, 'x' | 'X'))?.is_some()
                && self.peek()?.is_some_and(|c| c.is_ascii_hexdigit())
            {
                radix = Some(16);
            } else {
                (self.file.position, self.rest) = start;
                radix = radix.or(Some(if is_zero { 8 } else { 10 }));
            }
        }

        let radix = radix.unwrap_or(10);
        let mut value: Option<Option<i128>> = None;
        while let Some(digit) = self.eat(|c| c.is_digit(radix))? {
            let digit = i128::from(digit.to_digit(radix).unwrap_or_default());
            value = Some(match value {
                None => Some(digit),
                Some(value) => {
                    value.and_then(|value| value.checked_mul(i128::from(radix))?.checked_add(digit))
                }
            });
        }
        Ok(value.map(|value| value.map(|value| if is_negative { -value } else { value })))
    }

    /// 小数の表記を読む。数字がなければ`None`を返す。
    fn float(&mut self) -> Result<Option<String>, FileError> {
        let is_digit = |c: char| c.is_ascii_digit();
        let mut text = String::new();
        text.extend(self.eat(|c| matches!(c, '+' | '-'))?);
        let integer = self.take_while(is_digit)?;
        text.push_str(&integer);
        let mut has_digit = !integer.is_empty();
        if let Some(point) = self.eat(|c| c == '.')? {
            let fraction = self.take_while(is_digit)?;
            has_digit |= !fraction.is_empty();
            text.push(point);
            text.push_str(&fraction);
        }
        if !has_digit {
            return Ok(None);
        }

        // 指数の数字がなければ、`e`の前までを読む。
        let end = self.file.position;
        if self.eat(|c| matches!(c, 'e' | 'E'))?.is_some() {
            let sign = self.eat(|c| matches!(c, '+' | '-'))?;
            let exponent = self.take_while(is_digit)?;
            if exponent.is_empty() {
                self.file.position = end;
            } else {
                text.push('e');
                text.extend(sign);
                text.push_str(&exponent);
            }
        }
        Ok(Some(text))
    }

    fn skip_space(&mut self) -> Result<(), FileError> {
        while self.eat(is_space)?.is_some() {}
        Ok(())
    }

    fn take_while(&mut self, accepts: impl Fn(char) -> bool) -> Result<String, FileError> {
        let mut text = String::new();
        while let Some(character) = self.eat(&accepts)? {
            text.push(character);
        }
        Ok(text)
    }

    fn peek(&mut self) -> Result<Option<char>, FileError> {
        if self.rest == 0 {
            return Ok(None);
        }
        let next = self.file.peek_char(self.char_code)?;
        Ok(next.map(|(character, _)| character))
    }

    /// 次の文字が`accepts`を満たせば、読み進めて返す。
    fn eat(&mut self, accepts: impl Fn(char) -> bool) -> Result<Option<char>, FileError> {
        if self.rest == 0 {
            return Ok(None);
        }
        let next = self.file.peek_char(self.char_code)?;
        Ok(next
            .filter(|&(character, _)| accepts(character))
            .map(|(character, length)| {
                self.file.position += length;
                self.rest -= 1;
                character
            }))
    }
}
