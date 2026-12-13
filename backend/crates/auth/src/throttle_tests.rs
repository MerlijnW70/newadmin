use super::*;

const IP: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 1));

#[test]
fn limits_match_the_policy() {
    assert_eq!(LOGIN_WINDOW.as_secs(), 900);
    let limits = [
        (Scope::EmailIp, "email_ip", 5),
        (Scope::Ip, "ip", 50),
        (Scope::Email, "email", 100),
        (Scope::Device, "device", 10),
        (Scope::PasswordChange, "password_change", 5),
        (Scope::Mfa, "mfa", 5),
        (Scope::Reauth, "reauth", 5),
        (Scope::Passkey, "passkey", 20),
        (Scope::OauthRegister, "oauth_register", 20),
        (Scope::OauthToken, "oauth_token", 60),
        (Scope::VerifyResend, "verify_resend", 3),
        (Scope::ResetEmail, "reset_email", 5),
        (Scope::ResetIp, "reset_ip", 20),
        (Scope::SignupExisting, "signup_existing", 3),
        (Scope::Signup, "signup", 10),
    ];
    for (scope, name, limit) in limits {
        assert_eq!((scope.as_str(), scope.limit()), (name, limit));
        let window = match name {
            "oauth_register" | "verify_resend" | "reset_email" | "reset_ip" | "signup" => 3600,
            "oauth_token" => 60,
            "signup_existing" => 86_400,
            _ => 900,
        };
        assert_eq!(scope.window().as_secs(), window, "{name}");
    }
    let names: Vec<&str> = SCOPES.iter().map(|scope| scope.as_str()).collect();
    let listed: Vec<&str> = limits.iter().map(|(_, name, _)| *name).collect();
    assert_eq!(names, listed);
}

#[test]
fn keys_are_hashed_with_their_scope_prefix() {
    let expected: [u8; 32] = Sha256::digest(b"email:ann@example.com").into();
    assert_eq!(email_key("  Ann@Example.COM "), expected);
    let ip: [u8; 32] = Sha256::digest(b"ip:192.0.2.1").into();
    assert_eq!(ip_key(IP), ip);
    let pair: [u8; 32] = Sha256::digest(b"email_ip:ann@example.com|192.0.2.1").into();
    assert_eq!(email_ip_key(" ANN@example.com", IP), pair);
    let token = Token::generate();
    let mut device = b"device:".to_vec();
    device.extend_from_slice(&token.hash());
    let device: [u8; 32] = Sha256::digest(&device).into();
    assert_eq!(device_key(&token), device);
}

#[test]
fn each_path_has_its_own_scopes() {
    let token = Token::generate();
    let device = LoginPath::Device(&token);
    assert_eq!(keys(device), vec![(Scope::Device, device_key(&token))]);
    assert_eq!(success_key(device), (Scope::Device, device_key(&token)));
    let open = LoginPath::Open {
        email: "ann@example.com",
        ip: IP,
    };
    let expected = vec![
        (Scope::EmailIp, email_ip_key("ann@example.com", IP)),
        (Scope::Ip, ip_key(IP)),
        (Scope::Email, email_key("ann@example.com")),
    ];
    assert_eq!(keys(open), expected);
    assert_eq!(success_key(open), expected[0]);
    let user = UserId::new();
    let text = format!("password_change:{}", user.as_uuid());
    let key: [u8; 32] = Sha256::digest(text.as_bytes()).into();
    assert_eq!(password_change_key(user), key);
    let change = LoginPath::PasswordChange(user);
    assert_eq!(keys(change), vec![(Scope::PasswordChange, key)]);
    assert_eq!(success_key(change), (Scope::PasswordChange, key));
    let text = format!("mfa:{}", user.as_uuid());
    let key: [u8; 32] = Sha256::digest(text.as_bytes()).into();
    assert_eq!(mfa_key(user), key);
    let mfa = LoginPath::Mfa(user);
    assert_eq!(keys(mfa), vec![(Scope::Mfa, key)]);
    assert_eq!(success_key(mfa), (Scope::Mfa, key));
    let text = format!("reauth:{}", user.as_uuid());
    let key: [u8; 32] = Sha256::digest(text.as_bytes()).into();
    assert_eq!(reauth_key(user), key);
    let reauth = LoginPath::Reauth(user);
    assert_eq!(keys(reauth), vec![(Scope::Reauth, key)]);
    assert_eq!(success_key(reauth), (Scope::Reauth, key));
    let key: [u8; 32] = Sha256::digest(b"passkey:192.0.2.1").into();
    assert_eq!(passkey_key(IP), key);
    let passkey = LoginPath::Passkey(IP);
    assert_eq!(keys(passkey), vec![(Scope::Passkey, key)]);
    assert_eq!(success_key(passkey), (Scope::Passkey, key));
    let key: [u8; 32] = Sha256::digest(b"oauth_register:192.0.2.1").into();
    assert_eq!(oauth_register_key(IP), key);
    let register = LoginPath::OauthRegister(IP);
    assert_eq!(keys(register), vec![(Scope::OauthRegister, key)]);
    assert_eq!(success_key(register), (Scope::OauthRegister, key));
    let key: [u8; 32] = Sha256::digest(b"oauth_token:192.0.2.1").into();
    assert_eq!(oauth_token_key(IP), key);
    let token = LoginPath::OauthToken(IP);
    assert_eq!(keys(token), vec![(Scope::OauthToken, key)]);
    assert_eq!(success_key(token), (Scope::OauthToken, key));
    let text = format!("verify_resend:{}", user.as_uuid());
    let key: [u8; 32] = Sha256::digest(text.as_bytes()).into();
    assert_eq!(verify_resend_key(user), key);
    let resend = LoginPath::VerifyResend(user);
    assert_eq!(keys(resend), vec![(Scope::VerifyResend, key)]);
    assert_eq!(success_key(resend), (Scope::VerifyResend, key));
    let email: [u8; 32] = Sha256::digest(b"reset_email:ann@example.com").into();
    assert_eq!(reset_email_key(" Ann@Example.com"), email);
    let ip: [u8; 32] = Sha256::digest(b"reset_ip:192.0.2.1").into();
    assert_eq!(reset_ip_key(IP), ip);
    let reset = LoginPath::Reset {
        email: "ann@example.com",
        ip: IP,
    };
    let expected = vec![(Scope::ResetEmail, email), (Scope::ResetIp, ip)];
    assert_eq!(keys(reset), expected);
    assert_eq!(success_key(reset), expected[0]);
    let key: [u8; 32] = Sha256::digest(b"signup_existing:ann@example.com").into();
    assert_eq!(signup_existing_key(" Ann@Example.com"), key);
    let existing = LoginPath::SignupExisting("ann@example.com");
    assert_eq!(keys(existing), vec![(Scope::SignupExisting, key)]);
    assert_eq!(success_key(existing), (Scope::SignupExisting, key));
    let key: [u8; 32] = Sha256::digest(b"signup:192.0.2.1").into();
    assert_eq!(signup_key(IP), key);
    let signup = LoginPath::Signup(IP);
    assert_eq!(keys(signup), vec![(Scope::Signup, key)]);
    assert_eq!(success_key(signup), (Scope::Signup, key));
}

#[test]
fn lock_ids_come_from_scope_and_key_and_are_sorted() {
    let key = email_key("ann@example.com");
    let digest = Sha256::digest([b"email|".as_slice(), key.as_slice()].concat());
    let first: [u8; 8] = std::array::from_fn(|index| digest[index]);
    assert_eq!(lock_id(Scope::Email, &key), i64::from_be_bytes(first));
    assert_ne!(lock_id(Scope::Email, &key), lock_id(Scope::Ip, &key));
    assert_eq!(lock_id(Scope::Email, &key), lock_id(Scope::Email, &key));
    let open = LoginPath::Open {
        email: "ann@example.com",
        ip: IP,
    };
    let mut expected: Vec<i64> = keys(open)
        .iter()
        .map(|(scope, key)| lock_id(*scope, key))
        .collect();
    assert_ne!(lock_ids(open), expected);
    expected.sort();
    assert_eq!(lock_ids(open), expected);
    assert_eq!(lock_ids(LoginPath::Signup(IP)).len(), 1);
}
