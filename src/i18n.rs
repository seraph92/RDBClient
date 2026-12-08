// 한국어와 영어 UI 문자열을 현재 설정 언어에 맞게 반환하는 다국어 지원 모듈

use crate::config::Language;

pub fn tr<'a>(lang: Language, ko: &'a str, en: &'a str) -> &'a str {
    match lang {
        Language::Ko => ko,
        Language::En => en,
    }
}
