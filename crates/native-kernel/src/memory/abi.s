push rbx
push rbp
push r12
push r13
push r14
push r15
mov rcx, rsp
and rsp, -16
sub rsp, 16
mov [rsp], rcx
mov rbx, 0x12345
mov rbp, 0x23456
mov r12, 0x34567
mov r13, 0x45678
mov r14, 0x56789
mov r15, 0x6789a
call rax
xor eax, eax
cmp rbx, 0x12345
jne 2f
cmp rbp, 0x23456
jne 2f
cmp r12, 0x34567
jne 2f
cmp r13, 0x45678
jne 2f
cmp r14, 0x56789
jne 2f
cmp r15, 0x6789a
jne 2f
mov eax, 1
2:
mov rsp, [rsp]
pop r15
pop r14
pop r13
pop r12
pop rbp
pop rbx
