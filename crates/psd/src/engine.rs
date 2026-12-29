//! Parse the small data-only dictionary language used for Photoshop text
//! style runs. There is no operator evaluation or reference resolution.
use serde_json::{Map,Value};
use super::object::CAP;

struct Parser<'a>{input:&'a [u8],nodes:usize}
impl Parser<'_>{
    fn space(&mut self){
        let n=self.input.iter().take_while(|c|c.is_ascii_whitespace()||**c==0).count();
        self.input=&self.input[n..];
    }
    fn prefix(&mut self,p:&[u8])->bool{
        if let Some(t)=self.input.strip_prefix(p){self.input=t;true}else{false}
    }
    fn token(&mut self)->Option<&str>{
        let n=self.input.iter().take_while(|c|!c.is_ascii_whitespace()&&!b"/[]<>()\0".contains(c)).count();
        if n==0||n>128{return None;}
        let (s,rest)=self.input.split_at(n);
        self.input=rest;std::str::from_utf8(s).ok()
    }
    fn string(&mut self)->Option<String>{
        let mut text=vec![];
        while let Some((&byte,rest))=self.input.split_first(){
            self.input=rest;
            match byte{
                b')'=>{
                    if let Some(raw)=text.strip_prefix(&[254u8,255]){
                        if raw.len()%2!=0{return None;}
                        let units=raw.chunks_exact(2).map(|p|u16::from_be_bytes([p[0],p[1]])).collect::<Vec<_>>();
                        return String::from_utf16(&units).ok();
                    }
                    return String::from_utf8(text).ok();
                }
                b'\\'=>{
                    let (&c,rest)=self.input.split_first()?;
                    text.push(c);self.input=rest;
                }
                other=>text.push(other),
            }
        }
        None
    }
    fn parse(&mut self,depth:u8)->Option<Value>{
        if depth>28{return None;}
        self.nodes=self.nodes.checked_sub(1)?;
        self.space();
        if self.prefix(b"<<"){
            let mut map=Map::new();
            loop{
                self.space();
                if self.prefix(b">>"){return Some(Value::Object(map));}
                if !self.prefix(b"/"){return None;}
                let name=self.token()?.to_owned();
                if map.insert(name,self.parse(depth+1)?).is_some(){return None;}
            }
        }
        if self.prefix(b"["){
            let mut list=vec![];
            loop{
                self.space();
                if self.prefix(b"]"){return Some(Value::Array(list));}
                list.push(self.parse(depth+1)?);
            }
        }
        if self.prefix(b"("){return Some(Value::String(self.string()?));}
        if self.prefix(b"/"){return Some(Value::String(self.token()?.into()));}
        Some(match self.token()?{
            "true"=>Value::Bool(true),"false"=>Value::Bool(false),"null"=>Value::Null,
            n=>if let Ok(i)=n.parse::<i64>(){Value::from(i)}else{
                Value::Number(serde_json::Number::from_f64(n.parse::<f64>().ok()?)?)
            },
        })
    }
}
pub(super) fn decode(input:&[u8])->Option<Value>{
    if input.len()>CAP{return None;}
    let mut reader=Parser{input,nodes:32768};
    let value=reader.parse(0)?;
    reader.space();
    if !reader.input.is_empty()||!value.is_object(){return None;}
    Some(value)
}
fn emit(value:&Value,bytes:&mut Vec<u8>)->Option<()>{
    if bytes.len()>CAP{return None;}
    match value{
        Value::Null=>bytes.extend_from_slice(b"null"),
        Value::Bool(flag)=>bytes.extend_from_slice(if *flag{b"true"}else{b"false"}),
        Value::Number(n)=>{
            if n.is_f64(){
                let s=format!("{:.7}",n.as_f64()?);
                let trimmed=s.trim_end_matches('0');
                bytes.extend_from_slice(trimmed.as_bytes());
                if trimmed.ends_with('.'){bytes.push(b'0');}
            }else{bytes.extend_from_slice(n.to_string().as_bytes());}
        }
        Value::String(text)=>{
            bytes.extend_from_slice(b"(\xfe\xff");
            for x in text.encode_utf16().flat_map(u16::to_be_bytes){
                if matches!(x,b'('|b')'|b'\\'){bytes.push(b'\\');}
                bytes.push(x);
            }
            bytes.push(b')');
        }
        Value::Array(arr)=>{
            bytes.push(b'[');
            for item in arr{bytes.push(b' ');emit(item,bytes)?;}
            bytes.extend_from_slice(b" ]");
        }
        Value::Object(obj)=>{
            bytes.extend_from_slice(b"<<\n");
            for (key,val) in obj{
                if !key.bytes().all(|c|c.is_ascii_alphanumeric()){return None;}
                bytes.push(b'/');bytes.extend_from_slice(key.as_bytes());bytes.push(b' ');
                emit(val,bytes)?;
                bytes.push(b'\n');
            }
            bytes.extend_from_slice(b">>");
        }
    }
    Some(())
}
pub(super) fn encode(value:&Value)->Option<Vec<u8>>{
    let mut data=b"\n\n".to_vec();
    emit(value,&mut data)?;
    (data.len()<=CAP).then_some(data)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn literal_utf16_and_untrusted_run_limits(){
        let expected=serde_json::json!({"Foo":[-2,0.25,true,{"Value":"A文(\\)🤍\r"}]});
        assert_eq!(decode(&encode(&expected).unwrap()).unwrap(),expected);
        assert!(decode(b"<< /Value .5 /Value 1 >>").is_none());
        assert!(decode(b"<< /A 1 /B 2 >> run").is_none());
        assert!(decode(b"<< /A (abc").is_none());
        assert!(decode(&[b'[';128]).is_none());
    }
}
